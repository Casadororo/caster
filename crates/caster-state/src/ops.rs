//! The ops of this crate (architecture §8.2): state, economy, recovery, questions, decisions, owner acts, queue.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). Text output is compact
//! (architecture §8.1); agents use `--json`.

use crate::economy::{self, QuotaMode};
use crate::evidence::Readers;
use crate::snapshot::{self, compute};
use crate::{Detail, Evidence, SliceState, StatusOutput, owner, recover};
use caster_contracts::config::SpecialistSection;
use caster_contracts::economy::{Budget, QuotaOutput, Usage};
use caster_contracts::flow::PlannedSlice;
use caster_contracts::input::{
    AllowProtectedInput, AskAddInput, AskAnswerInput, AskBoardInput, AskListInput, AskReleaseInput, AttestPrivateInput,
    BaselineAcceptInput, BudgetInput, CancelInput, CharterOpenInput, DecisionAddInput, DecisionListInput,
    EvidenceFileInput, GoInput, HoldInput, IncludePart, MachineInput, NextInput, OwnerStateInput, ProofShowInput,
    QueueNoteInput, QueueShowInput, QuotaInput, RecoverInput, RequestInput, SessionListInput, SignoffInput,
    SliceExplainInput, SliceListInput, SliceNewInput, SliceShowInput, SpecialistListInput, SpecialistShowInput,
    StatusInput,
};
use caster_contracts::ledger::{ActKind, OwnerAct, Provenance};
use caster_contracts::owner::{
    AskAdd, AskAnswer, AskBoard, AskList, AskRelease, CharterOpenOutput, DecisionAdd, DecisionList, OwnerActOutput,
    QueueNote, QueueShow,
};
use caster_contracts::session::SessionList;
use caster_contracts::state::{
    EvidenceFileOutput, EvidenceItem, Flag, NextAction, NextOutput, OwnerState, ProofShow, RecoverOutput, SliceDetail,
    SliceList, SliceNewOutput, SliceRow, SpecialistDetail, SpecialistList, SpecialistRow, Stage, StageExplain,
    StatusSnapshot,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::ledger::{Filter, Ledger};
use caster_op::{Capability, Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, Role};
use std::fmt::Write as _;

/// How many actions `next` returns without `--limit`.
const DEFAULT_NEXT: usize = 10;
/// The waiting slices `next` lists by name; the rest are counted.
const WAITING_SHOWN: usize = 5;

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster status` (reads): the project's state: the card (--card) or the full snapshot (--full).
pub struct StatusOp;

impl Op for StatusOp {
    const NAME: &'static str = "status";
    const CLI: &'static [&'static str] = &["status"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The project's state: the card (--card) or the full snapshot (--full)";
    const DATA_CONTRACT: &'static str = "caster.status/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("status", McpFamily::Core, McpMeta::LANE_ROLES));
    type Input = StatusInput;
    type Output = StatusOutput;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        // The command line refuses the pair through clap; a JSON input (MCP) is refused here the same way.
        if input.card && input.full {
            return Err(CasterError::new(
                caster_contracts::ErrorCode::Usage,
                "--card and --full cannot be used together",
            ));
        }
        if input.full {
            Ok(StatusOutput::Full(crate::snapshot(ctx, Detail::Full)?))
        } else {
            Ok(StatusOutput::Card(crate::snapshot(ctx, Detail::Card)?.card))
        }
    }
}

/// `caster next` (reads): ranked next actions with ready-to-run payloads.
pub struct NextOp;

impl Op for NextOp {
    const NAME: &'static str = "next";
    const CLI: &'static [&'static str] = &["next"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Ranked next actions with ready-to-run payloads";
    const DATA_CONTRACT: &'static str = "caster.next/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("next", McpFamily::Core, McpMeta::ORCHESTRATOR_ROLES));
    type Input = NextInput;
    type Output = NextOut;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let limit = input
            .limit
            .map_or(DEFAULT_NEXT, |l| usize::try_from(l).unwrap_or(usize::MAX));
        let c = compute(ctx, &mut Readers::default(), QuotaMode::Live)?;
        snapshot::store(ctx, &c.snapshot);
        let mut out = NextOutput::default();
        out.verdict = c.budget.verdict;
        out.actions = c.actions.into_iter().take(limit).collect();
        out.waiting = c.snapshot.waiting;
        Ok(out.into())
    }
}

/// An output whose data is the contract type `T`, which it serialises as (with that contract's JSON Schema), and
/// `E`, more for the text only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextPlus<T, E>(pub T, pub E);

/// `next`'s output: the `caster.next/1` data, whose `waiting` slices (each with the dependencies it waits on) the
/// text lists after the ranked actions.
pub type NextOut = Out<NextOutput>;

/// `queue show`'s output: the `caster.queue.show/1` data and, for the default day, the UTC-named queue file of
/// today that the text points at (see [`owner::queue_show`]).
pub type QueueShowOut = TextPlus<QueueShow, Option<String>>;

/// A slice that waits: its ID, its stage (planned or briefed) and the dependencies that have not merged.
pub type Waiting = caster_contracts::state::WaitingSlice;

impl<T, E> std::ops::Deref for TextPlus<T, E> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: serde::Serialize, E> serde::Serialize for TextPlus<T, E> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<T: caster_op::schemars::JsonSchema, E> caster_op::schemars::JsonSchema for TextPlus<T, E> {
    fn inline_schema() -> bool {
        T::inline_schema()
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        T::schema_name()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }
    fn json_schema(generator: &mut caster_op::schemars::SchemaGenerator) -> caster_op::schemars::Schema {
        T::json_schema(generator)
    }
}

/// `caster slice list` (reads): list slices with their stage and flags.
pub struct SliceListOp;

impl Op for SliceListOp {
    const NAME: &'static str = "slice.list";
    const CLI: &'static [&'static str] = &["slice", "list"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List slices with their stage and flags";
    const DATA_CONTRACT: &'static str = "caster.slice.list/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("slices", McpFamily::Core, McpMeta::LANE_ROLES));
    type Input = SliceListInput;
    type Output = Out<SliceList>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let since = match input.since.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) => Some(
                chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map_err(|_| CasterError::new(ErrorCode::Usage, format!("invalid date {d}: use yyyy-mm-dd")))?,
            ),
            None => None,
        };
        let snap = crate::snapshot(ctx, Detail::Full)?;
        let rows: Vec<SliceRow> = snap
            .slices
            .into_iter()
            .filter(|r| input.stage.is_none_or(|s| r.stage == s))
            .filter(|r| input.track.as_deref().is_none_or(|t| r.track == t.trim()))
            .filter(|r| input.flag.is_none_or(|f| r.flags.contains(&f)))
            .filter(|r| since.is_none_or(|d| r.updated.is_some_and(|u| u.date_naive() >= d)))
            .collect();
        let (rows, next_cursor) = owner::page(rows, input.cursor.as_deref(), input.limit)?;
        let mut out = SliceList::default();
        out.rows = rows;
        out.next_cursor = next_cursor;
        Ok(out.into())
    }
}

/// `caster slice show` (reads): show one slice: its row, evidence, review and brief.
pub struct SliceShowOp;

impl Op for SliceShowOp {
    const NAME: &'static str = "slice.show";
    const CLI: &'static [&'static str] = &["slice", "show"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show one slice: its row, evidence, review and brief";
    const DATA_CONTRACT: &'static str = "caster.slice.show/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("slice", McpFamily::Core, McpMeta::LANE_ROLES));
    type Input = SliceShowInput;
    type Output = Out<SliceDetail>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let (e, s) = find_slice(ctx, &input.id)?;
        let mut d = SliceDetail::default();
        d.row = s.row.clone();
        d.planned = s.facts.planned.clone();
        d.brief_path = s.facts.brief_path.clone();
        d.brief_commit = s.facts.brief_commit.clone();
        d.lane_head = s.facts.lane_head.clone();
        d.merge_sha = s.facts.merge_sha.clone();
        d.report = s.facts.report.clone();
        d.gate = s.facts.gate.clone();
        if input.include.contains(&IncludePart::Review) {
            d.review = e.reviews.get(&s.facts.review_key).cloned();
        }
        if input.include.contains(&IncludePart::Evidence) {
            d.evidence = s.evidence.clone();
        }
        Ok(d.into())
    }
}

/// `caster slice explain` (reads): explain a slice's stage from its evidence.
pub struct SliceExplainOp;

impl Op for SliceExplainOp {
    const NAME: &'static str = "slice.explain";
    const CLI: &'static [&'static str] = &["slice", "explain"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Explain a slice's stage from its evidence";
    const DATA_CONTRACT: &'static str = "caster.slice.explain/1";
    type Input = SliceExplainInput;
    type Output = Out<StageExplain>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let (_, s) = find_slice(ctx, &input.id)?;
        let mut out = StageExplain::default();
        out.id = s.id.raw.clone();
        out.stage = s.row.stage;
        out.flags = s.row.flags.clone();
        out.chain = s.evidence.clone();
        Ok(out.into())
    }
}

/// `caster slice new` (writes the repository): add a planned slice to the plan.
pub struct SliceNewOp;

impl Op for SliceNewOp {
    const NAME: &'static str = "slice.new";
    const CLI: &'static [&'static str] = &["slice", "new"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Add a planned slice to the plan";
    const DATA_CONTRACT: &'static str = "caster.slice.new/1";
    type Input = SliceNewInput;
    type Output = Out<SliceNewOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        slice_new(ctx, input).map(Into::into)
    }
}

/// `caster session list` (reads): list agent sessions.
pub struct SessionListOp;

impl Op for SessionListOp {
    const NAME: &'static str = "session.list";
    const CLI: &'static [&'static str] = &["session", "list"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List agent sessions";
    const DATA_CONTRACT: &'static str = "caster.session.list/1";
    type Input = SessionListInput;
    type Output = Out<SessionList>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        ctx.caps.require(Capability::ReadClaudeData)?;
        let mut out = SessionList::default();
        out.sessions = ctx.providers.sessions.sessions(input.all)?;
        Ok(out.into())
    }
}

/// `caster budget` (reads): the budget verdict, the pace and the calibration.
pub struct BudgetOp;

impl Op for BudgetOp {
    const NAME: &'static str = "budget";
    const CLI: &'static [&'static str] = &["budget"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The budget verdict, the pace and the calibration";
    const DATA_CONTRACT: &'static str = "caster.budget/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("budget", McpFamily::Economy, McpMeta::ORCHESTRATOR_ROLES));
    type Input = BudgetInput;
    type Output = Out<Budget>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let p = ctx.project()?;
        let ledger = Ledger::open(&p.ops_dir)?.read(&Filter::default())?;
        let usage = economy::usages(ctx, QuotaMode::Live);
        Ok(economy::budget_of(ctx, &usage, &ledger, input.calibrate).into())
    }
}

/// `caster quota` (reads): quota windows per provider, with their history.
pub struct QuotaOp;

impl Op for QuotaOp {
    const NAME: &'static str = "quota";
    const CLI: &'static [&'static str] = &["quota"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Quota windows per provider, with their history";
    const DATA_CONTRACT: &'static str = "caster.quota/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("quota", McpFamily::Economy, McpMeta::ORCHESTRATOR_ROLES));
    type Input = QuotaInput;
    type Output = Out<QuotaOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let provider = input.provider.as_deref().map(str::trim).filter(|x| !x.is_empty());
        if let Some(name) = provider
            && ctx.providers.quota(name).is_none()
        {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("no quota source named {name}"),
            ));
        }
        let mut out = QuotaOutput::default();
        out.usage = economy::usages(ctx, QuotaMode::Live)
            .into_iter()
            .filter(|u| provider.is_none_or(|n| u.provider == n))
            .collect();
        if let Some(h) = input.history.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            let span = economy::parse_span(h).ok_or_else(|| {
                CasterError::new(
                    ErrorCode::Usage,
                    format!("invalid history span {h}: use 90m, 24h or 7d"),
                )
            })?;
            out.history = economy::history(ctx, ctx.now() - span)
                .into_iter()
                .filter(|q| provider.is_none_or(|n| q.source == n))
                .collect();
        }
        Ok(out.into())
    }
}

/// `caster recover` (reads): recovery actions after a cut, a dead run or a stale lane.
pub struct RecoverOp;

impl Op for RecoverOp {
    const NAME: &'static str = "recover";
    const CLI: &'static [&'static str] = &["recover"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Recovery actions after a cut, a dead run or a stale lane";
    const DATA_CONTRACT: &'static str = "caster.recover/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "recover",
        McpFamily::Recovery,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = RecoverInput;
    type Output = Out<RecoverOutput>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        let p = ctx.project()?;
        let (g, c) = snapshot::grammar(p)?;
        let e = crate::gather(ctx)?;
        let slices = crate::derive(&e, &g, &c, ctx.now());
        Ok(recover::recover(ctx, &e, &slices).into())
    }
}

/// `caster specialist list` (reads): the project's specialists, from its config (specialists §9.3). No MCP tool,
/// and kept off the reviewer's allowlist (`caster_hooks::REVIEWER_WITHHELD`): a review never takes a specialist's
/// canon as input.
pub struct SpecialistListOp;

impl Op for SpecialistListOp {
    const NAME: &'static str = "specialist.list";
    const CLI: &'static [&'static str] = &["specialist", "list"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the project's specialists: name, charter, owned paths, classes, models";
    const DATA_CONTRACT: &'static str = "caster.specialist.list/1";
    type Input = SpecialistListInput;
    type Output = Out<SpecialistList>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        let p = ctx.project()?;
        let mut out = SpecialistList::default();
        out.specialists = p
            .config
            .specialists
            .iter()
            .map(|(id, s)| specialist_row(p, id, s))
            .collect();
        Ok(out.into())
    }
}

/// `caster specialist show` (reads): one specialist, by ID or display name: its config block, the parts of its
/// directory that exist and its charter track's slices. No MCP tool, and off the reviewer's allowlist, like
/// `specialist list`.
pub struct SpecialistShowOp;

impl Op for SpecialistShowOp {
    const NAME: &'static str = "specialist.show";
    const CLI: &'static [&'static str] = &["specialist", "show"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show one specialist: its config, its directory and its charter track's slices";
    const DATA_CONTRACT: &'static str = "caster.specialist.show/1";
    type Input = SpecialistShowInput;
    type Output = Out<SpecialistDetail>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let p = ctx.project()?;
        let (id, s) = find_specialist(p, &input.id)?;
        let mut d = SpecialistDetail::default();
        d.row = specialist_row(p, id, s);
        d.config = s.clone();
        d.path = format!("{SPECIALISTS_DIR}/{id}");
        d.parts = specialist_dir(p, id)
            .map(|dir| {
                SPECIALIST_PARTS
                    .iter()
                    .filter(|part| dir.join(part).is_dir())
                    .map(|part| (*part).to_string())
                    .collect()
            })
            .unwrap_or_default();
        let charter = s.charter.trim();
        if !charter.is_empty() {
            let (g, c) = snapshot::grammar(p)?;
            let e = crate::gather(ctx)?;
            d.charter_slices = crate::derive(&e, &g, &c, ctx.now())
                .into_iter()
                .filter(|x| g.charter_track_id(&x.id.raw).as_deref() == Some(charter))
                .map(|x| x.row)
                .collect();
        }
        Ok(d.into())
    }
}

/// `caster proof show` (reads): a slice's proof receipts that count, newest first, each run with its result, value,
/// threshold, evidence directory and the files its manifest lists, and each receipt with the goldens its rubrics name
/// (specialists §7.4, §9.3). With the ID `remeasure`, the engine's re-measures of the proof environment, each with the
/// files of the golden directories it captures again (§6.5). No MCP tool, and off the reviewer's allowlist
/// (`caster_hooks::REVIEWER_WITHHELD`): a review is blind to receipts and to the ops dir (R-REV-01, R-REV-02).
pub struct ProofShowOp;

impl Op for ProofShowOp {
    const NAME: &'static str = "proof.show";
    const CLI: &'static [&'static str] = &["proof", "show"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show a slice's proof receipts, newest first: each run's result, value and threshold";
    const DATA_CONTRACT: &'static str = "caster.proof.show/1";
    type Input = ProofShowInput;
    type Output = Out<ProofShow>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        // The environment's re-measure (specialists §6.5) is no slice: its receipts are read as one's.
        if input.id.trim() == crate::proof::REMEASURE {
            let e = crate::gather(ctx)?;
            return crate::proof::show(ctx, &e, crate::proof::REMEASURE, false).map(Into::into);
        }
        let (e, s) = find_slice(ctx, &input.id)?;
        crate::proof::show_slice(ctx, &e, &s).map(Into::into)
    }
}

/// `caster evidence file` (reads): one file of a run's evidence, by its manifest entry only (specialists §7.4,
/// §9.3): a name the manifest does not list, a path that leaves the run's directory, or a link or reparse point on
/// the way is refused. With the run `golden`, one golden the receipt's rubrics name, read from git at its integration
/// head. With the ID `remeasure`, a file of a re-measure's runs or of a golden it captures again (§6.5). No MCP tool,
/// and off the reviewer's allowlist, like `proof show`.
pub struct EvidenceFileOp;

/// `evidence file`'s output: the `caster.evidence.file/1` data and, for the text, the file as text when it is one.
pub type EvidenceFileOut = TextPlus<EvidenceFileOutput, Option<String>>;

impl Op for EvidenceFileOp {
    const NAME: &'static str = "evidence.file";
    const CLI: &'static [&'static str] = &["evidence", "file"];
    const FAMILY: Family = Family::State;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str =
        "Read one file of a run's proof evidence by its manifest entry, or a golden of its receipt";
    const DATA_CONTRACT: &'static str = "caster.evidence.file/1";
    type Input = EvidenceFileInput;
    type Output = EvidenceFileOut;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let (e, id) = if input.id.trim() == crate::proof::REMEASURE {
            (crate::gather(ctx)?, crate::proof::REMEASURE.to_string())
        } else {
            let (e, s) = find_slice(ctx, &input.id)?;
            (e, s.id.raw)
        };
        crate::proof::evidence_file(ctx, &e, &id, &input.sha, &input.run, &input.file)
            .map(|(out, text)| TextPlus(out, text))
    }
}

/// The roles that may call MCP `ask_add`: the orchestrator and the owner's sessions, and the agent roles of the
/// engine's steps (engine §7), which the PreToolUse hook lets through only from an engine step's registered session.
pub const ASK_ROLES: &[Role] = &[
    Role::Owner,
    Role::Orchestrator,
    Role::Interactive,
    Role::Lane,
    Role::Reviewer,
    Role::BriefWriter,
    Role::Fixer,
    Role::Planner,
    Role::Decider,
];

/// `caster ask add` (writes the ops dir): add a question for the owner.
pub struct AskAddOp;

impl Op for AskAddOp {
    const NAME: &'static str = "ask.add";
    const CLI: &'static [&'static str] = &["ask", "add"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Add a question for the owner";
    const DATA_CONTRACT: &'static str = "caster.ask.add/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("ask_add", McpFamily::Owner, ASK_ROLES));
    type Input = AskAddInput;
    type Output = Out<AskAdd>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::ask_add(ctx, &input).map(Into::into)
    }
}

/// `caster ask list` (reads): list the owner's questions.
pub struct AskListOp;

impl Op for AskListOp {
    const NAME: &'static str = "ask.list";
    const CLI: &'static [&'static str] = &["ask", "list"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the owner's questions";
    const DATA_CONTRACT: &'static str = "caster.ask.list/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("questions", McpFamily::Owner, McpMeta::ORCHESTRATOR_ROLES));
    type Input = AskListInput;
    type Output = Out<AskList>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::ask_list(ctx, input.open, input.cursor.as_deref(), input.limit).map(Into::into)
    }
}

/// `caster ask answer` (an owner act): answer a question (owner act).
pub struct AskAnswerOp;

impl Op for AskAnswerOp {
    const NAME: &'static str = "ask.answer";
    const CLI: &'static [&'static str] = &["ask", "answer"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Answer a question (owner act)";
    const DATA_CONTRACT: &'static str = "caster.ask.answer/1";
    type Input = AskAnswerInput;
    type Output = Out<AskAnswer>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::ask_answer(ctx, input.n, &input.text).map(Into::into)
    }
}

/// `caster ask release` (an owner act): the engine's waiting steps resume now (owner act).
pub struct AskReleaseOp;

impl Op for AskReleaseOp {
    const NAME: &'static str = "ask.release";
    const CLI: &'static [&'static str] = &["ask", "release"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Resume the engine's waiting steps now, with defaults for the unanswered (owner act)";
    const DATA_CONTRACT: &'static str = "caster.ask.release/1";
    type Input = AskReleaseInput;
    type Output = Out<AskRelease>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::ask_release(ctx).map(Into::into)
    }
}

/// `caster ask board` (reads): the questions as a board, optionally as an HTML file.
pub struct AskBoardOp;

impl Op for AskBoardOp {
    const NAME: &'static str = "ask.board";
    const CLI: &'static [&'static str] = &["ask", "board"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The questions as a board, optionally as an HTML file";
    const DATA_CONTRACT: &'static str = "caster.ask.board/1";
    type Input = AskBoardInput;
    type Output = Out<AskBoard>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::ask_board(ctx, input.html.as_deref()).map(Into::into)
    }
}

/// `caster decision add` (writes the ops dir): record a decision from an answered question, or from text (owner act).
pub struct DecisionAddOp;

impl Op for DecisionAddOp {
    const NAME: &'static str = "decision.add";
    const CLI: &'static [&'static str] = &["decision", "add"];
    const FAMILY: Family = Family::Owner;
    /// Effect Ops for `--from-question`; the free-text form is an owner act, so the body requires
    /// `Capability::OwnerAct` for it.
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Record a decision from an answered question, or from text (owner act)";
    const DATA_CONTRACT: &'static str = "caster.decision.add/1";
    type Input = DecisionAddInput;
    type Output = Out<DecisionAdd>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::decision_add(ctx, input.from_question, input.text.as_deref()).map(Into::into)
    }
}

/// `caster decision list` (reads): list the decisions.
pub struct DecisionListOp;

impl Op for DecisionListOp {
    const NAME: &'static str = "decision.list";
    const CLI: &'static [&'static str] = &["decision", "list"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the decisions";
    const DATA_CONTRACT: &'static str = "caster.decision.list/1";
    type Input = DecisionListInput;
    type Output = Out<DecisionList>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::decision_list(ctx).map(Into::into)
    }
}

/// `caster owner state` (reads): the hold, the sign-offs and the open questions.
pub struct OwnerStateOp;

impl Op for OwnerStateOp {
    const NAME: &'static str = "owner.state";
    const CLI: &'static [&'static str] = &["owner", "state"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The hold, the sign-offs and the open questions";
    const DATA_CONTRACT: &'static str = "caster.owner.state/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "owner_state",
        McpFamily::Owner,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = OwnerStateInput;
    type Output = Out<OwnerState>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::owner_state(ctx).map(Into::into)
    }
}

/// `caster hold` (an owner act): put work on hold (owner act); with a specialist's name, that specialist alone
/// (R-SPEC-05).
pub struct HoldOp;

impl Op for HoldOp {
    const NAME: &'static str = "hold";
    const CLI: &'static [&'static str] = &["hold"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Put work on hold (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = HoldInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        match input.specialist.as_deref() {
            Some(name) => owner::specialist_act(ctx, ActKind::Hold, name, input.reason.as_deref()).map(Into::into),
            None => owner::record_act(ctx, "hold", owner::act(ActKind::Hold, input.reason.as_deref())).map(Into::into),
        }
    }
}

/// `caster go` (an owner act): lift the hold (owner act); with a specialist's name, lift that specialist's hold alone
/// (R-SPEC-05); with `--request`, let one request's held quote into the plan instead (specialists §5.1).
pub struct GoOp;

impl Op for GoOp {
    const NAME: &'static str = "go";
    const CLI: &'static [&'static str] = &["go"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Lift the hold (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = GoInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        match (input.request.as_deref(), input.specialist.as_deref()) {
            (Some(_), Some(_)) => Err(CasterError::new(
                ErrorCode::Usage,
                "caster go: name a specialist or a request, not both",
            )),
            (Some(request), None) => owner::go_request(ctx, request, input.reason.as_deref()).map(Into::into),
            (None, Some(name)) => {
                owner::specialist_act(ctx, ActKind::Go, name, input.reason.as_deref()).map(Into::into)
            }
            (None, None) => {
                owner::record_act(ctx, "go", owner::act(ActKind::Go, input.reason.as_deref())).map(Into::into)
            }
        }
    }
}

/// `caster signoff` (an owner act): sign off an owner gate (owner act).
pub struct SignoffOp;

impl Op for SignoffOp {
    const NAME: &'static str = "signoff";
    const CLI: &'static [&'static str] = &["signoff"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Sign off an owner gate (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = SignoffInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::signoff(ctx, &input.gate, input.reason.as_deref()).map(Into::into)
    }
}

/// `caster allow-protected` (an owner act): let a slice change protected paths at merge (owner act).
pub struct AllowProtectedOp;

impl Op for AllowProtectedOp {
    const NAME: &'static str = "allow-protected";
    const CLI: &'static [&'static str] = &["allow-protected"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Let a slice change protected paths at merge (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = AllowProtectedInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::allow_protected(ctx, &input).map(Into::into)
    }
}

/// `caster baseline accept` (an owner act): accept the candidate goldens a slice's plan entry rebaselines, at the
/// commit its `REBASELINE_PENDING` refusal names; with `--env`, the environment's re-measure the engine ran on an
/// integration head (specialists §6.5).
pub struct BaselineAcceptOp;

impl Op for BaselineAcceptOp {
    const NAME: &'static str = "baseline.accept";
    const CLI: &'static [&'static str] = &["baseline", "accept"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str =
        "Accept the candidate goldens a slice rebaselines, or the environment's re-measure (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = BaselineAcceptInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        match (input.env.as_deref(), input.id.as_deref(), input.sha.as_deref()) {
            (Some(env), None, None) => owner::remeasure_accept(ctx, env).map(Into::into),
            (Some(_), _, _) => Err(CasterError::new(
                ErrorCode::Usage,
                "caster baseline accept: name a slice and its refused commit, or --env and the re-measure's head, \
                 not both",
            )),
            (None, id, sha) => {
                owner::baseline_accept(ctx, id.unwrap_or_default(), sha.unwrap_or_default()).map(Into::into)
            }
        }
    }
}

/// `caster attest-private` (an owner act): attest that the origin remote is private (owner act).
pub struct AttestPrivateOp;

impl Op for AttestPrivateOp {
    const NAME: &'static str = "attest-private";
    const CLI: &'static [&'static str] = &["attest-private"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Attest that the origin remote is private (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = AttestPrivateInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::attest_private(ctx, input.remote.as_deref()).map(Into::into)
    }
}

/// `caster request` (an owner act): ask specialists by name, or the Head (owner act).
pub struct RequestOp;

impl Op for RequestOp {
    const NAME: &'static str = "request";
    const CLI: &'static [&'static str] = &["request"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Ask specialists by name, or the Head (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = RequestInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::request(ctx, &input.to, &input.text).map(Into::into)
    }
}

/// `caster cancel` (an owner act): withdraw an open request, or drop a held quote (owner act).
pub struct CancelOp;

impl Op for CancelOp {
    const NAME: &'static str = "cancel";
    const CLI: &'static [&'static str] = &["cancel"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Withdraw an open request, or drop a held quote (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = CancelInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::cancel(ctx, &input.request).map(Into::into)
    }
}

/// `caster charter open` (an owner act): open a specialist's next charter slice (owner act).
pub struct CharterOpenOp;

impl Op for CharterOpenOp {
    const NAME: &'static str = "charter.open";
    const CLI: &'static [&'static str] = &["charter", "open"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Open a specialist's next charter slice (owner act)";
    const DATA_CONTRACT: &'static str = "caster.charter.open/1";
    type Input = CharterOpenInput;
    type Output = Out<CharterOpenOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::charter::charter_open(ctx, &input.specialist, &input.goal, input.commit).map(Into::into)
    }
}

/// `caster machine` (an owner act): let the proof jobs that wait for the machine run now (owner act).
pub struct MachineOp;

impl Op for MachineOp {
    const NAME: &'static str = "machine";
    const CLI: &'static [&'static str] = &["machine"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Let the proof jobs that wait for the machine run now (owner act)";
    const DATA_CONTRACT: &'static str = "caster.owner.act/1";
    type Input = MachineInput;
    type Output = Out<OwnerActOutput>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::machine(ctx).map(Into::into)
    }
}

/// `caster queue note` (writes the ops dir): add a note to today's queue.
pub struct QueueNoteOp;

impl Op for QueueNoteOp {
    const NAME: &'static str = "queue.note";
    const CLI: &'static [&'static str] = &["queue", "note"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Add a note to today's queue";
    const DATA_CONTRACT: &'static str = "caster.queue.note/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("queue_note", McpFamily::Core, McpMeta::SCRIBE_ROLES));
    type Input = QueueNoteInput;
    type Output = Out<QueueNote>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::queue_note(ctx, &input.text).map(Into::into)
    }
}

/// `caster queue show` (reads): show a day's queue.
pub struct QueueShowOp;

impl Op for QueueShowOp {
    const NAME: &'static str = "queue.show";
    const CLI: &'static [&'static str] = &["queue", "show"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show a day's queue";
    const DATA_CONTRACT: &'static str = "caster.queue.show/1";
    type Input = QueueShowInput;
    type Output = QueueShowOut;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        owner::queue_show(ctx, input.date.as_deref()).map(|(show, utc_named)| TextPlus(show, utc_named))
    }
}

// ----- helpers of the op bodies -----

/// The evidence and the derived state of one slice. The ID may be a known slice's short form (its step), when
/// exactly one known slice has that step.
fn find_slice(ctx: &Ctx, raw: &str) -> Result<(Evidence, SliceState), CasterError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "a slice ID is required"));
    }
    let p = ctx.project()?;
    let (g, c) = snapshot::grammar(p)?;
    let e = crate::gather(ctx)?;
    let mut slices = crate::derive(&e, &g, &c, ctx.now());
    let pos = slices.iter().position(|s| s.id.raw == raw).or_else(|| {
        let ids = crate::known_ids(&e, &g, &c);
        let found = ids.find_known(&g, raw);
        match found.as_slice() {
            [one] if raw.chars().all(|ch| ch.is_ascii_alphanumeric()) => {
                slices.iter().position(|s| s.id.raw == one.raw)
            }
            _ => None,
        }
    });
    match pos {
        Some(i) => Ok((e, slices.swap_remove(i))),
        None => Err(snapshot::unknown_slice(raw)),
    }
}

/// The directory every specialist's own lives under, `specialists/<id>/` (specialists §3.2).
const SPECIALISTS_DIR: &str = "specialists";

/// The parts of a specialist's directory (specialists §3.2), in the order `specialist show` lists them.
const SPECIALIST_PARTS: &[&str] = &["canon", "proof", "playbook", "research"];

/// A specialist's directory in the integration worktree, `specialists/<id>/`, when it is a directory there. `None`
/// as well for an ID CFG032 refuses, which a config that did not go through validation may hold: such an ID never
/// becomes a path.
fn specialist_dir(p: &caster_op::ProjectHandle, id: &str) -> Option<std::path::PathBuf> {
    if !caster_core::config::is_specialist_id(id) {
        return None;
    }
    let dir = crate::paths::integration_dir(p).join(SPECIALISTS_DIR).join(id);
    dir.is_dir().then_some(dir)
}

/// The `specialist list` row of the specialist `id`: its block summarised, and whether its directory exists.
fn specialist_row(p: &caster_op::ProjectHandle, id: &str, s: &SpecialistSection) -> SpecialistRow {
    let mut r = SpecialistRow::default();
    r.id = id.to_string();
    r.name = s.name.trim().to_string();
    r.scope = s.scope.trim().to_string();
    r.charter = s.charter.trim().to_string();
    r.owns = s.owns.clone();
    r.classes = s.classes.keys().cloned().collect();
    r.models = s.models.clone();
    r.paused = s.paused;
    r.directory = specialist_dir(p, id).is_some();
    r
}

/// The specialist `raw` names: its ID, or its display name folded as `request` folds it
/// ([`caster_core::owner::request_target`]).
pub(crate) fn find_specialist<'a>(
    p: &'a caster_op::ProjectHandle,
    raw: &str,
) -> Result<(&'a str, &'a SpecialistSection), CasterError> {
    use caster_core::owner::RequestTarget;
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "a specialist ID is required"));
    }
    let id = match caster_core::owner::request_target(&p.config, raw) {
        RequestTarget::One(id) => id,
        RequestTarget::Ambiguous(ids) => {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "{raw:?} is the display name of {}: name one by its ID",
                    ids.join(" and ")
                ),
            ));
        }
        RequestTarget::Unknown => String::new(),
    };
    p.config
        .specialists
        .get_key_value(&id)
        .map(|(k, s)| (k.as_str(), s))
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("no specialist is named {raw:?}: caster specialist list shows the project's specialists"),
            )
        })
}

/// `slice new <ID>`: a `[[slice]]` table appended to the plan. Never in an agent's environment
/// ([`caster_op::refuse_agent_writer`], E3): the engine adds its planner's slices in its own process. Never a charter
/// slice (specialists §9.3): those open only by an owner act ([`crate::charter`]). A `touches` entry that starts with
/// `@` is one of the two machine leases (specialists §8, [`crate::next::unknown_tokens`]).
fn slice_new(ctx: &Ctx, input: SliceNewInput) -> Result<SliceNewOutput, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "slice new")?;
    let p = ctx.project()?;
    let id = input.id.trim();
    if id.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "caster slice new: a slice ID is required",
        ));
    }
    let g = caster_core::ids::IdGrammar::from_cfg(&p.config.ids)?;
    if !g.is_id(id) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{id} is not a slice ID of this project's grammar (ids.track, ids.step)"),
        ));
    }
    // Specialists §9.3: a charter slice opens only by an owner act, through [`crate::charter`], never through this
    // op, whatever its input says.
    if g.is_charter_id(id) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "{id} is a charter slice ID (<TRACK>0, <TRACK>0-S<n>), which only an owner act opens: the owner runs \
                 caster charter open <specialist> \"<goal>\""
            ),
        ));
    }
    for d in &input.depends {
        if !g.is_id(d.trim()) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("--depends {d} is not a slice ID"),
            ));
        }
    }
    let executor = caster_core::conventions::PRIMARY_EXECUTOR.to_string();
    let gate = input.gate.as_deref().map(str::trim).unwrap_or("").to_string();
    if !gate.is_empty() && !p.config.owner_gates.iter().any(|x| x.name.trim() == gate) {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no owner gate named {gate} in [[owner_gates]]"),
        ));
    }
    let mut s = PlannedSlice::default();
    s.id = id.to_string();
    s.title = input.title.as_deref().map(str::trim).unwrap_or("").to_string();
    s.depends = input
        .depends
        .iter()
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
        .collect();
    s.executor = executor;
    s.gate = gate;
    let list = |v: &[String]| -> Vec<String> {
        v.iter()
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };
    s.touches = list(&input.touches);
    // A token in `touches` is a machine lease (specialists §8), never another `@` word: a typo would take no lease.
    if let Some(t) = crate::next::unknown_tokens(&s.touches).first() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "--touches {t} is no machine lease: a touches entry that starts with @ is {} or {}",
                crate::next::MACHINE_DISPLAY,
                crate::next::MACHINE_QUIET
            ),
        ));
    }
    s.lenses = list(&input.lenses);
    s.class = input.class.as_deref().map(str::trim).unwrap_or("").to_string();
    if let Some(r) = input.request.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        let digits = r.strip_prefix('R').unwrap_or("");
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("--request {r} is not a request ID (R<n>)"),
            ));
        }
        s.request = r.to_string();
    }
    let rule = input.route_rule.as_deref().map(str::trim).unwrap_or("");
    let why = input.route_why.as_deref().map(str::trim).unwrap_or("");
    if !rule.is_empty() || !why.is_empty() {
        if rule.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "--route-why needs --route-rule: a route records the rule and why",
            ));
        }
        let mut r = caster_contracts::flow::SliceRoute::default();
        r.rule = rule.to_string();
        r.why = why.to_string();
        s.route = Some(r);
    }
    // Rebaseline items (specialists §6.5) are exam item names, each once; which exam defines them, and whether it is
    // the slice's specialist's, is the engine's `check_plan`'s (it reads the exam at the integration head).
    for item in list(&input.rebaseline) {
        if caster_formats::exam::item_specialist(&item).is_none() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("--rebaseline {item} is not an exam item name (<specialist>.<name>)"),
            ));
        }
        if !s.rebaseline.contains(&item) {
            s.rebaseline.push(item);
        }
    }
    // The lock covers the read too, so a concurrent writer cannot lose an update (`--plan` writes nothing).
    let lock = if ctx.plan_only() {
        None
    } else {
        Some(caster_io::opsfs::lock(&p.ops_dir)?)
    };
    // A slice of a request the owner cancelled is never added (specialists §5.1): read under the lock the cancel is
    // recorded under, so the engine's `slices` step, which read its plan file before a cancel dropped it, adds no
    // slice of it after. Only when the slice is written: a plan step's dry run (`--plan`) checks shapes, and intake
    // drops the outcome of a request cancelled meanwhile itself.
    if let Some(n) = caster_core::owner::request_number(&s.request).filter(|_| !ctx.plan_only()) {
        let mut acts = caster_io::ledger::Filter::default();
        acts.kinds = vec!["owner.act".into()];
        let events = caster_io::ledger::Ledger::open(&p.ops_dir)?.read(&acts)?;
        if caster_core::owner::request_cancelled(&events, n) {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!(
                    "{id} is not added: the owner cancelled {}, the request it serves",
                    caster_core::owner::request_id(n)
                ),
            ));
        }
    }
    let (path, text) = owner::plan_text(p)?;
    owner::parse_plan(&text)?;
    let new_text = caster_formats::plan::add(&text, &s).map_err(|e| match e {
        caster_formats::FormatError::Invalid(m) if m.contains("already planned") => {
            CasterError::new(ErrorCode::TxnConflict, m)
        }
        other => other.into_error(ErrorCode::Usage),
    })?;
    let mut out = SliceNewOutput::default();
    let commit = if input.commit {
        Some(PlanCommit::prepare(ctx, p, &g, std::slice::from_ref(&s))?)
    } else {
        None
    };
    let existed = path.exists();
    if !ctx.plan_only() {
        caster_io::fsx::atomic_write(&path, new_text.as_bytes())?;
    }
    // The commit runs the gate hook, which may take minutes: other writers wait for the plan write only.
    drop(lock);
    if let Some(c) = commit {
        out.subject = c.subject.clone();
        if !ctx.plan_only() {
            let head = c.head();
            out.sha = c.commit().inspect_err(|_| {
                // A commit that stayed holds the plan written: nothing to undo.
                if c.head() == head {
                    let old = existed.then_some(text.as_str());
                    undo_plan_write(&p.ops_dir, &path, &new_text, old);
                }
            })?;
        }
    }
    out.slice = s;
    out.plan_path = p.config.paths.plan.clone();
    Ok(out)
}

/// Undoes `slice new`'s plan write after its commit failed, so the same `slice new --commit` runs again once the
/// gate passes: the old text goes back (`None`: the file did not exist), under the ops lock, unless another writer
/// changed the plan since. Best effort: the commit's error is the one reported.
fn undo_plan_write(ops_dir: &std::path::Path, path: &std::path::Path, written: &str, old: Option<&str>) {
    let Ok(_lock) = caster_io::opsfs::lock(ops_dir) else {
        return;
    };
    if !std::fs::read(path).is_ok_and(|now| now == written.as_bytes()) {
        return;
    }
    match old {
        Some(old) => {
            let _ = caster_io::fsx::atomic_write(path, old.as_bytes());
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `slice new --commit` (and `charter open --commit`): the plan file committed alone on the integration branch, with
/// the plan subject and a `Caster-Plan` trailer per slice added (architecture §3.4), through the main root's hooks
/// like every caster commit.
pub(crate) struct PlanCommit {
    git: caster_io::gitx::Git,
    rel: String,
    /// The plan's index entry before the commit stages it, put back if the commit fails.
    staged_before: Option<caster_io::gitx::IndexEntry>,
    pub(crate) subject: String,
    trailers: Vec<(String, String)>,
    hooks: std::path::PathBuf,
}

impl PlanCommit {
    /// Checks everything before the plan is written: the integration worktree is on its branch and holds no
    /// other staged change, and the subject carries no secret. The subject's summary is the title of a lone slice
    /// (`plan <ID>` without one), or `plan <ID>, <ID>...` for several.
    pub(crate) fn prepare(
        ctx: &Ctx,
        p: &caster_op::ProjectHandle,
        g: &caster_core::ids::IdGrammar,
        slices: &[PlannedSlice],
    ) -> Result<Self, CasterError> {
        use crate::paths::{git_env, integration_dir};
        use caster_core::conventions::{CommitKind, Conventions};
        let git = caster_io::gitx::Git::open_with(&integration_dir(p), git_env(&ctx.env))?;
        let branch = p.config.git.integration_branch.trim();
        let current = git.current_branch()?;
        if current.as_deref() != Some(branch) {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!(
                    "the integration worktree is on {}, not {branch}; the plan commit goes on {branch}",
                    current.as_deref().unwrap_or("a detached HEAD")
                ),
            ));
        }
        // `paths.plan` is relative to the integration worktree, whose top level is the repository's.
        let plan = p.config.paths.plan.trim().replace('\\', "/");
        // The same segments `project_path` joins, so the path matches git's own spelling of the staged file.
        let rel = plan
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect::<Vec<_>>()
            .join("/");
        if rel.is_empty() || plan.starts_with("@ops/") || rel.split('/').any(|c| c == "..") {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("paths.plan ({plan}) is not in the repository, so it cannot be committed"),
            ));
        }
        let others: Vec<String> = git.staged_paths()?.into_iter().filter(|x| *x != rel).collect();
        if !others.is_empty() {
            return Err(CasterError::new(
                ErrorCode::DirtyTree,
                format!(
                    "other changes are staged in the integration worktree ({}); a plan commit holds the plan only",
                    caster_io::text::one_line(&others.join(", "), 120)
                ),
            ));
        }
        let ids = slices
            .iter()
            .map(|s| {
                g.parse(&s.id)
                    .ok_or_else(|| CasterError::new(ErrorCode::Usage, format!("{} is not a slice ID", s.id)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let summary = match slices {
            [] => return Err(CasterError::new(ErrorCode::Internal, "a plan commit adds no slice")),
            [s] if !s.title.is_empty() => s.title.clone(),
            [s] => format!("plan {}", s.id),
            many => format!(
                "plan {}",
                many.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", ")
            ),
        };
        caster_formats::secrets::guard(&summary)?;
        let conv = Conventions::from_cfg(&p.config.commits, g)?;
        let kind = CommitKind::Plan { ids };
        let staged_before = git.index_entry(&rel)?;
        Ok(Self {
            subject: conv.subject_at(&kind, &summary, None, ctx.now().date_naive()),
            trailers: conv.trailers(&kind),
            hooks: p.main_root.join(p.config.git.hooks_path.trim()),
            git,
            rel,
            staged_before,
        })
    }

    /// Stages the plan file and commits it through the gate (`Git::commit_gated`: refused before it runs while
    /// the integration worktree holds anything else, put back when no pass is recorded for its tree); returns the
    /// SHA. When the commit fails or does not stay, the plan's index entry is put back as it was, so nothing stays
    /// staged; a commit that stayed though it reports an error ([`PlanCommit::head`] moved) keeps its index.
    pub(crate) fn commit(&self) -> Result<String, CasterError> {
        let head = self.head();
        self.git.add(&[&self.rel])?;
        self.git
            .commit_gated(&self.subject, "", &self.trailers, &self.hooks)
            .inspect_err(|_| {
                if self.head() == head {
                    let _ = self.git.restore_index_entry(&self.rel, self.staged_before.as_ref());
                }
            })
    }

    /// The integration worktree's `HEAD`, `None` before its first commit.
    pub(crate) fn head(&self) -> Option<String> {
        self.git.head().ok()
    }
}

// ----- text renderings -----

fn stage_word(s: Stage) -> &'static str {
    match s {
        Stage::Planned => "planned",
        Stage::Briefed => "briefed",
        Stage::Building => "building",
        Stage::Built => "built",
        Stage::Reviewed => "reviewed",
        Stage::Merged => "merged",
        Stage::Pushed => "pushed",
        Stage::SignedOff => "signed_off",
        _ => "unknown",
    }
}

fn flag_word(f: Flag) -> &'static str {
    match f {
        Flag::Held => "held",
        Flag::Rejected => "rejected",
        Flag::Diagnose => "diagnose",
        Flag::Stalled => "stalled",
        Flag::Cut => "cut",
        Flag::Undecided => "undecided",
        Flag::StaleReview => "stale_review",
        Flag::GateMissing => "gate_missing",
        Flag::Blocked => "blocked",
        _ => "flag",
    }
}

pub(crate) fn act_word(a: ActKind) -> &'static str {
    match a {
        ActKind::Hold => "hold",
        ActKind::Go => "go",
        ActKind::Signoff => "signoff",
        ActKind::Answer => "answer",
        ActKind::ClaimOrchestrator => "claim_orchestrator",
        ActKind::AllowProtected => "allow_protected",
        ActKind::AttestPrivate => "attest_private",
        ActKind::Release => "release",
        ActKind::Charter => "charter",
        ActKind::Request => "request",
        ActKind::Cancel => "cancel",
        ActKind::Hire => "hire",
        ActKind::Accept => "accept",
        ActKind::Machine => "machine",
        _ => "act",
    }
}

fn kind_word(k: caster_contracts::state::ActionKind) -> &'static str {
    use caster_contracts::state::ActionKind as K;
    match k {
        K::Push => "push",
        K::Merge => "merge",
        K::Decide => "decide",
        K::Review => "review",
        K::Resume => "resume",
        K::Relaunch => "relaunch",
        K::CheckStalled => "check_stalled",
        K::Launch => "launch",
        K::Brief => "brief",
        K::Proof => "proof",
        K::AskOwner => "ask_owner",
        _ => "action",
    }
}

/// A stage word in its tone, padded to `width` after the colour: done stages green, a lane at work in the accent.
fn stage_painted(o: &RenderOpts, s: Stage, width: usize) -> String {
    let w = stage_word(s);
    let painted = match s {
        Stage::Merged | Stage::Pushed | Stage::SignedOff => o.good(w),
        Stage::Building => o.accent(w),
        _ => w.to_string(),
    };
    padded(painted, w, width)
}

/// `painted` (the colour of `plain`) followed by the spaces that pad `plain` to `width` characters.
fn padded(painted: String, plain: &str, width: usize) -> String {
    let n = width.saturating_sub(plain.chars().count());
    painted + &" ".repeat(n)
}

/// Flags as `[a,b]`, each in its tone: red for what went wrong, cyan for the owner's hold, the accent otherwise.
fn flags_painted(o: &RenderOpts, flags: &[Flag]) -> String {
    let words: Vec<String> = flags
        .iter()
        .map(|f| {
            let w = flag_word(*f);
            match f {
                Flag::Rejected | Flag::Cut | Flag::Stalled | Flag::GateMissing | Flag::Blocked => o.alarm(w),
                Flag::Held => o.owner(w),
                _ => o.accent(w),
            }
        })
        .collect();
    format!("[{}]", words.join(","))
}

/// The budget verdict in its tone: `go` green, `slow` the accent, `hold` red.
fn verdict_painted(o: &RenderOpts, v: caster_contracts::economy::Verdict) -> String {
    let w = snapshot::verdict_word(v);
    paint_verdict(o, w)
}

fn paint_verdict(o: &RenderOpts, w: &str) -> String {
    match w {
        "go" => o.good(w),
        "slow" => o.accent(w),
        "hold" => o.alarm(w),
        _ => w.to_string(),
    }
}

/// The card's fact text (shared with the hooks, so never coloured itself) with its labels in their tones.
fn card_painted(text: &str, o: &RenderOpts) -> String {
    if !o.color {
        return text.to_string();
    }
    let label = |line: &str, prefix: &str, paint: &dyn Fn(&str) -> String| {
        line.strip_prefix(prefix).map(|rest| format!("{}{rest}", paint(prefix)))
    };
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        let painted = if let Some(rest) = body.strip_prefix("Project ") {
            let (name, tail) = rest.split_once(' ').unwrap_or((rest, ""));
            Some(
                format!("{} {tail}", o.strong(&format!("Project {name}")))
                    .trim_end()
                    .to_string(),
            )
        } else if body.starts_with("Work is on hold") {
            Some(o.alarm(body))
        } else if let Some(rest) = body.strip_prefix("Budget verdict: ") {
            let end = rest.find([',', '.']).unwrap_or(rest.len());
            let (word, tail) = rest.split_at(end);
            Some(format!("Budget verdict: {}{tail}", paint_verdict(o, word)))
        } else if body == "Nothing is running." {
            Some(o.dim(body))
        } else {
            label(body, "Running:", &|p| o.accent(p))
                .or_else(|| label(body, "Ready:", &|p| o.accent(p)))
                .or_else(|| label(body, "Owner:", &|p| o.owner(p)))
                .or_else(|| label(body, "Warning:", &|p| o.accent(p)))
        };
        out.push_str(painted.as_deref().unwrap_or(body));
        out.push_str(nl);
    }
    out
}

fn row_line(r: &SliceRow, o: &RenderOpts) -> String {
    let mut s = format!(
        "{} {}",
        padded(o.strong(&r.id), &r.id, 12),
        stage_painted(o, r.stage, 10)
    );
    if !r.flags.is_empty() {
        let _ = write!(s, " {}", flags_painted(o, &r.flags));
    }
    if r.executor != caster_core::conventions::PRIMARY_EXECUTOR && !r.executor.is_empty() {
        let _ = write!(s, " {}", o.dim(&format!("({})", r.executor)));
    }
    if !r.title.is_empty() {
        let _ = write!(s, " {}", r.title);
    }
    s.trim_end().to_string()
}

/// One evidence line: `+` (green) for evidence found, the whole line faint for evidence missing.
fn chain_line(i: &EvidenceItem, o: &RenderOpts) -> String {
    if !i.matched {
        return format!(
            "  {}",
            o.dim(&format!("- {:<10} {:<8} {}", stage_word(i.stage), i.source, i.detail))
        );
    }
    format!(
        "  {} {:<10} {} {}",
        o.good("+"),
        stage_word(i.stage),
        padded(o.dim(&i.source), &i.source, 8),
        i.detail
    )
}

/// The kind of an action in its tone: owner questions cyan, checks of a lane in trouble red, the rest the accent.
fn kind_painted(o: &RenderOpts, k: caster_contracts::state::ActionKind) -> String {
    use caster_contracts::state::ActionKind as K;
    let w = kind_word(k);
    match k {
        K::AskOwner => o.owner(w),
        K::CheckStalled => o.alarm(w),
        _ => o.accent(w),
    }
}

fn action_line(a: &NextAction, o: &RenderOpts) -> String {
    let mut s = format!("{} {}", o.dim(&format!("{}.", a.rank)), kind_painted(o, a.kind));
    if let Some(id) = &a.id {
        let _ = write!(s, " {}", o.strong(id));
    }
    let _ = write!(s, ": {}", a.why);
    let d = &a.do_;
    let what = match (&d.agent, &d.prompt, &d.tool, &d.cmd) {
        (Some(agent), Some(prompt), _, _) => format!("{agent} \u{2190} {prompt}"),
        (agent, None, Some(tool), _) => {
            let call = match &d.args {
                Some(v) => format!("{tool} {v}"),
                None => tool.clone(),
            };
            match agent {
                Some(agent) => format!("{call} \u{2192} {agent}"),
                None => call,
            }
        }
        (_, _, _, Some(cmd)) => cmd.clone(),
        _ => String::new(),
    };
    if !what.is_empty() {
        let _ = write!(s, "\n   {} {what}", o.dim("do:"));
    }
    s
}

fn usage_line(u: &Usage) -> String {
    let mut s = u.provider.clone();
    for w in &u.windows {
        let _ = write!(s, "  {} {:.0} %", w.label, w.used);
        if let Some(r) = w.resets {
            let _ = write!(s, " (resets {})", r.format("%Y-%m-%d %H:%M UTC"));
        }
    }
    if u.windows.is_empty() {
        s.push_str("  no reading");
    }
    if u.stale {
        s.push_str("  [stale]");
    }
    if let Some(n) = &u.note {
        let _ = write!(s, "  ({n})");
    }
    s
}

/// The full snapshot as text: the card's facts, then one line per slice.
pub(crate) fn render_snapshot(s: &StatusSnapshot, out: &mut String, opts: &RenderOpts) {
    render_card(&s.card, out, opts);
    if !s.slices.is_empty() {
        let _ = writeln!(out, "{}", opts.strong("Slices:"));
        for r in &s.slices {
            out.push_str("  ");
            out.push_str(&row_line(r, opts));
            out.push('\n');
        }
    }
    let open = s.questions.iter().filter(|q| q.is_open()).count();
    if open > 0 {
        let _ = writeln!(out, "{} {open}", opts.owner("Open questions:"));
    }
    for e in &s.errors {
        let _ = writeln!(out, "{} {e}", opts.alarm("error:"));
    }
}

/// `status --card` as text: the card's facts, their labels in their tones.
pub(crate) fn render_card(c: &caster_contracts::state::StatusCard, out: &mut String, opts: &RenderOpts) {
    out.push_str(&card_painted(&crate::card_text(c), opts));
}

impl RenderText for NextOut {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let _ = writeln!(out, "Budget verdict: {}", verdict_painted(opts, self.0.verdict));
        if self.0.actions.is_empty() {
            out.push_str("Nothing to do.\n");
        }
        for a in &self.0.actions {
            out.push_str(&action_line(a, opts));
            out.push('\n');
        }
        // After the ranked actions: what waits, and on what (the first few; `--quiet` leaves them out). No brief or
        // launch is proposed for these.
        if self.0.waiting.is_empty() || opts.quiet {
            return;
        }
        let _ = writeln!(out, "{}", opts.dim("Waiting on a dependency:"));
        for w in self.0.waiting.iter().take(WAITING_SHOWN) {
            let _ = writeln!(
                out,
                "   {} {}",
                opts.strong(&w.id),
                opts.dim(&format!("{}, waits on {}", stage_word(w.stage), w.on.join(", ")))
            );
        }
        if self.0.waiting.len() > WAITING_SHOWN {
            let more = self.0.waiting.len() - WAITING_SHOWN;
            let _ = writeln!(out, "   {}", opts.dim(&format!("+{more} more (caster slice list)")));
        }
    }
}

impl RenderText for Out<SliceList> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if self.0.rows.is_empty() {
            out.push_str("No slices.\n");
        }
        for r in &self.0.rows {
            out.push_str(&row_line(r, opts));
            out.push('\n');
        }
        if let Some(c) = &self.0.next_cursor {
            let _ = writeln!(out, "(more: --cursor {c})");
        }
    }
}

impl RenderText for Out<SliceDetail> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let d = &self.0;
        out.push_str(&row_line(&d.row, opts));
        out.push('\n');
        if let Some(p) = &d.planned
            && !p.depends.is_empty()
        {
            let _ = writeln!(out, "  depends: {}", p.depends.join(", "));
        }
        for (k, v) in [
            ("brief", &d.brief_path),
            ("brief commit", &d.brief_commit),
            ("lane", &d.row.lane),
            ("lane head", &d.lane_head),
            ("merge", &d.merge_sha),
        ] {
            if let Some(v) = v {
                let _ = writeln!(out, "  {k}: {v}");
            }
        }
        if let Some(r) = &d.report {
            let _ = writeln!(out, "  report: accepted {:?} at {}", r.accepted, r.sha);
            // What the lane says went otherwise or is left, as data: what a rejected slice's owner reads.
            for (k, items) in [("deviation", &r.deviations), ("open", &r.open)] {
                for x in items.iter().filter(|x| !x.trim().is_empty()) {
                    let _ = writeln!(out, "    {k}: {}", crate::next::shown(x, 300));
                }
            }
        }
        if let Some(gr) = &d.gate {
            let _ = writeln!(out, "  gate: pass for tree {} ({}s)", gr.tree, gr.seconds);
        }
        if let Some(rv) = &d.review {
            let undecided = caster_formats::review::undecided(rv);
            let _ = writeln!(
                out,
                "  review: {} at {}, {} findings, {} undecided",
                rv.reviewer,
                rv.sha,
                rv.findings.len(),
                undecided.len()
            );
        }
        if !d.evidence.is_empty() {
            out.push_str("  evidence:\n");
            for i in &d.evidence {
                out.push_str(&chain_line(i, opts));
                out.push('\n');
            }
        }
    }
}

impl RenderText for Out<StageExplain> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let x = &self.0;
        let _ = write!(out, "{} is {}", opts.strong(&x.id), stage_painted(opts, x.stage, 0));
        if !x.flags.is_empty() {
            let _ = write!(out, " {}", flags_painted(opts, &x.flags));
        }
        out.push('\n');
        for i in &x.chain {
            out.push_str(&chain_line(i, opts));
            out.push('\n');
        }
    }
}

impl RenderText for Out<SliceNewOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let _ = writeln!(out, "planned {} in {}", opts.strong(&self.0.slice.id), self.0.plan_path);
    }
}

impl RenderText for Out<SessionList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.0.sessions.is_empty() {
            out.push_str("No sessions.\n");
        }
        for s in &self.0.sessions {
            let _ = writeln!(
                out,
                "{:<10} {:<10} {}{}",
                s.short_id,
                s.state,
                s.name,
                if s.live { "" } else { " (ended)" }
            );
        }
    }
}

impl RenderText for Out<Budget> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let b = &self.0;
        let _ = writeln!(out, "{}: {}", snapshot::verdict_word(b.verdict), b.reason);
        if let Some(p) = &b.pace {
            let burn = p
                .burn_per_hour
                .map(|x| format!("{x:.1} %/h"))
                .unwrap_or_else(|| "no burn yet".into());
            let _ = writeln!(
                out,
                "pace: {} ({burn})",
                if p.label.is_empty() { "unknown" } else { &p.label }
            );
        }
        let c = &b.calibration;
        if c.calibrated {
            let _ = writeln!(out, "calibrated: n {} r2 {:.2} slope {:.6}", c.n, c.r2, c.slope);
        } else {
            let _ = writeln!(out, "uncalibrated (n {}, r2 {:.2})", c.n, c.r2);
        }
    }
}

impl RenderText for Out<QuotaOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.0.usage.is_empty() {
            out.push_str("No quota readings.\n");
        }
        for u in &self.0.usage {
            out.push_str(&usage_line(u));
            out.push('\n');
        }
        if !self.0.history.is_empty() {
            let _ = writeln!(out, "history: {} readings", self.0.history.len());
        }
    }
}

impl RenderText for Out<RecoverOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        match self.0.cut_at {
            Some(t) => {
                let _ = writeln!(out, "Last cut: {}", t.format("%Y-%m-%d %H:%M UTC"));
            }
            None => out.push_str("No cut recorded.\n"),
        }
        if self.0.actions.is_empty() {
            out.push_str("Nothing to recover.\n");
        }
        for a in &self.0.actions {
            out.push_str(&action_line(a, opts));
            out.push('\n');
        }
    }
}

impl RenderText for Out<SpecialistList> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if self.0.specialists.is_empty() {
            out.push_str("No specialists.\n");
        }
        for r in &self.0.specialists {
            let mut facts: Vec<String> = Vec::new();
            if !r.charter.is_empty() {
                facts.push(format!("charter {}", r.charter));
            }
            if !r.owns.is_empty() {
                facts.push(format!("owns {}", r.owns.join(" ")));
            }
            if !r.classes.is_empty() {
                facts.push(format!("classes {}", r.classes.join(" ")));
            }
            if r.paused {
                facts.push(opts.owner("paused"));
            }
            if !r.directory {
                facts.push(opts.dim("no directory"));
            }
            let mut line = padded(opts.strong(&r.id), &r.id, 12);
            if !r.name.is_empty() {
                let _ = write!(line, " {}", r.name);
            }
            if !facts.is_empty() {
                let _ = write!(line, ": {}", facts.join("; "));
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
}

impl RenderText for Out<SpecialistDetail> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let d = &self.0;
        let c = &d.config;
        let mut head = opts.strong(&d.row.id);
        if !d.row.name.is_empty() {
            let _ = write!(head, " ({})", d.row.name);
        }
        if d.row.paused {
            let _ = write!(head, " {}", opts.owner("[paused]"));
        }
        out.push_str(&head);
        out.push('\n');
        let list = |v: &[String]| v.join(" ");
        for (k, v) in [
            ("scope", d.row.scope.clone()),
            ("charter", d.row.charter.clone()),
            ("slices", list(&c.slices)),
            ("owns", list(&c.owns)),
            ("lenses", list(&c.lenses)),
        ] {
            if !v.is_empty() {
                let _ = writeln!(out, "  {k}: {v}");
            }
        }
        for pr in &c.produces {
            let _ = writeln!(out, "  produces: {} for {}", pr.path, pr.to.join(" "));
        }
        for (name, cl) in &c.classes {
            let kind = if cl.taste {
                "taste".to_string()
            } else {
                format!("sample {}", cl.sample)
            };
            let _ = writeln!(out, "  class {name}: {kind}; {}", list(&cl.paths));
        }
        if !c.models.is_empty() {
            let models: Vec<String> = c.models.iter().map(|(role, m)| format!("{role}={m}")).collect();
            let _ = writeln!(out, "  models: {}", models.join(" "));
        }
        let _ = writeln!(out, "  max parallel: {}", c.max_parallel);
        if d.row.directory {
            let parts = if d.parts.is_empty() {
                "empty".to_string()
            } else {
                d.parts.join(" ")
            };
            let _ = writeln!(out, "  directory: {} ({parts})", d.path);
        } else {
            let _ = writeln!(out, "  directory: {} {}", d.path, opts.dim("(missing)"));
        }
        if !d.charter_slices.is_empty() {
            out.push_str("  charter slices:\n");
            for r in &d.charter_slices {
                let _ = writeln!(out, "    {}", row_line(r, opts));
            }
        }
    }
}

impl RenderText for Out<ProofShow> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let d = &self.0;
        if d.receipts.is_empty() {
            let _ = writeln!(out, "{}: no proof receipt", d.id);
            return;
        }
        let n = d.receipts.len();
        let _ = writeln!(
            out,
            "{}: {n} proof {}, newest first",
            d.id,
            if n == 1 { "receipt" } else { "receipts" }
        );
        for r in &d.receipts {
            let label = r.label.as_str();
            let label = match r.label {
                caster_contracts::proof::ReceiptLabel::Passed => opts.good(label),
                caster_contracts::proof::ReceiptLabel::Failed => opts.alarm(label),
                _ => opts.dim(label),
            };
            let _ = writeln!(
                out,
                "{label} {} lane {} on {}, commit {} ({})",
                r.ts.format("%Y-%m-%d %H:%M"),
                short8(&r.lane_head),
                short8(&r.integration),
                short8(&r.subject),
                r.step
            );
            for i in &r.items {
                let mut line = format!("  {:<9} {}", i.result.as_str(), i.item);
                for (k, v) in &i.args {
                    let _ = write!(line, " {k}={v}");
                }
                if let Some(v) = i.value {
                    let _ = write!(line, " = {v}");
                }
                if !i.threshold.is_empty() {
                    let _ = write!(line, " ({})", i.threshold);
                }
                if !i.run.is_empty() {
                    let kept = match i.files.len() {
                        _ if i.over_cap => ", over the cap".to_string(),
                        0 => String::new(),
                        1 => ", 1 file".to_string(),
                        n => format!(", {n} files"),
                    };
                    let _ = write!(line, " {}", opts.dim(&format!("[run {}{kept}]", i.run)));
                }
                if i.report {
                    let _ = write!(line, " {}", opts.dim("(report mode: a candidate golden)"));
                }
                if !i.note.is_empty() {
                    let _ = write!(line, ": {}", i.note);
                }
                out.push_str(&line);
                out.push('\n');
            }
            for g in &r.goldens {
                let item = if g.item.is_empty() { "-" } else { g.item.as_str() };
                let kind = if g.baseline { "baseline" } else { "golden" };
                let _ = writeln!(out, "  {kind:<9} {item} {}", g.path);
            }
        }
    }
}

impl RenderText for EvidenceFileOut {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        match &self.1 {
            Some(text) => {
                out.push_str(text);
                if !text.ends_with('\n') {
                    out.push('\n');
                }
            }
            None => {
                let _ = writeln!(
                    out,
                    "{}: {} bytes, sha256 {}; not text: --json gives its bytes in base64",
                    self.0.path, self.0.bytes, self.0.sha256
                );
            }
        }
    }
}

/// The first 8 characters of a SHA (all of a shorter one).
fn short8(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

impl RenderText for Out<AskAdd> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "question {} added to {} ({})", self.0.n, self.0.group, self.0.path);
    }
}

impl RenderText for Out<AskList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "{} open", self.0.open);
        for q in &self.0.questions {
            let mut s = format!("{}. {}", q.n, q.title);
            if let Some(d) = &q.default {
                let _ = write!(s, " (default {d})");
            }
            if !q.blocks.is_empty() {
                let _ = write!(s, " blocks {}", q.blocks.join(", "));
            }
            match q.answer.as_deref().filter(|a| !a.trim().is_empty()) {
                Some(a) => {
                    let _ = write!(s, " = {}", caster_io::text::one_line(a, 80));
                }
                None => s.push_str(" [open]"),
            }
            out.push_str(&s);
            out.push('\n');
        }
        if let Some(c) = &self.0.next_cursor {
            let _ = writeln!(out, "(more: --cursor {c})");
        }
    }
}

impl RenderText for Out<AskAnswer> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let state = if self.0.recorded {
            "recorded"
        } else {
            "not recorded (plan)"
        };
        let _ = writeln!(out, "answer to question {} {state}", self.0.n);
    }
}

impl RenderText for Out<AskRelease> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let state = if self.0.recorded {
            "recorded"
        } else {
            "not recorded (plan)"
        };
        let _ = writeln!(out, "{} {state}", act_line(&self.0.act));
        if self.0.steps.is_empty() {
            let _ = writeln!(out, "no step waits on the owner");
        } else {
            let _ = writeln!(out, "the engine resumes at its next tick: {}", self.0.steps.join(", "));
        }
    }
}

impl RenderText for Out<AskBoard> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "{} open questions", self.0.open);
        if let Some(h) = &self.0.html {
            let _ = writeln!(out, "board written to {h}");
        }
    }
}

impl RenderText for Out<DecisionAdd> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(
            out,
            "decision {} {} added to {}",
            self.0.entry.date, self.0.entry.title, self.0.path
        );
    }
}

impl RenderText for Out<DecisionList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.0.entries.is_empty() {
            out.push_str("No decisions.\n");
        }
        for e in &self.0.entries {
            let q = e.question.map(|n| format!("Q{n} ")).unwrap_or_default();
            let _ = writeln!(
                out,
                "{} {q}{}: {}",
                e.date,
                e.title,
                caster_io::text::one_line(&e.text, 100)
            );
        }
    }
}

impl RenderText for Out<OwnerState> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let s = &self.0;
        if s.hold.active {
            let since = s
                .hold
                .since
                .map(|t| t.format(" since %Y-%m-%d %H:%M UTC").to_string())
                .unwrap_or_default();
            let reason = s.hold.reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default();
            let _ = writeln!(out, "hold: active{since}{reason}");
        } else {
            out.push_str("hold: none\n");
        }
        for h in &s.held {
            let since = h
                .since
                .map(|t| t.format(" since %Y-%m-%d %H:%M UTC").to_string())
                .unwrap_or_default();
            let reason = h.reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default();
            let _ = writeln!(out, "held specialist: {}{since}{reason}", h.specialist);
        }
        let open: Vec<String> = s.open_questions.iter().map(u32::to_string).collect();
        let _ = writeln!(
            out,
            "open questions: {}",
            if open.is_empty() {
                "none".to_string()
            } else {
                open.join(", ")
            }
        );
        for g in &s.gates {
            let state = if g.signed_off { "signed off" } else { "not signed off" };
            let mut line = format!("gate {}: {state}", g.name);
            if !g.waiting_on.is_empty() {
                let _ = write!(line, ", waiting on {}", g.waiting_on.join(", "));
            }
            out.push_str(&line);
            out.push('\n');
        }
        for r in &s.protected {
            let _ = writeln!(
                out,
                "protected request {}: {} (refused {})",
                r.id,
                r.paths.join(", "),
                r.at.format("%Y-%m-%d %H:%M UTC")
            );
        }
        for r in &s.rebaseline {
            let sha8: String = r.sha.chars().take(8).collect();
            let _ = writeln!(
                out,
                "rebaseline {}: {} at {sha8} waits for your accept (refused {}): caster baseline accept {} {sha8}",
                r.id,
                r.items.join(", "),
                r.at.format("%Y-%m-%d %H:%M UTC"),
                r.id
            );
        }
        for r in &s.requests {
            let state = match &r.quote {
                Some(q) if q.go => format!("its quote of {} waits for your go", plural_tasks(q.tasks)),
                Some(q) => format!("its plan of {} waits with no intake line", plural_tasks(q.tasks)),
                None => "open".to_string(),
            };
            let _ = writeln!(
                out,
                "request {} to {}, {state}: {}",
                r.id,
                r.to.join(", "),
                shortened(&r.text, ACT_TEXT_SHOWN)
            );
        }
        for a in &s.recent {
            out.push_str(&act_line(a));
            out.push('\n');
        }
    }
}

fn act_line(a: &OwnerAct) -> String {
    let mut s = format!("act {}", act_word(a.act));
    for v in [&a.request, &a.specialist, &a.gate, &a.id, &a.remote_url, &a.reason]
        .into_iter()
        .flatten()
    {
        let _ = write!(s, " {v}");
    }
    if let Some(n) = a.question {
        let _ = write!(s, " Q{n}");
    }
    if !a.to.is_empty() {
        let _ = write!(s, " to {}", a.to.join(", "));
    }
    if let Some(t) = &a.text {
        let _ = write!(s, ": {}", shortened(t, ACT_TEXT_SHOWN));
    }
    let via = match &a.provenance {
        Some(Provenance::Tty(_)) => "tty",
        Some(Provenance::UserPrompt(_)) => "owner prompt",
        Some(Provenance::CockpitKey(_)) => "legacy terminal key",
        Some(Provenance::App(_)) => "app",
        _ => "none",
    };
    let _ = write!(s, " ({via})");
    s
}

/// How much of a request's text an act line shows.
const ACT_TEXT_SHOWN: usize = 80;

/// `1 task`, `22 tasks`.
fn plural_tasks(n: u32) -> String {
    format!("{n} task{}", if n == 1 { "" } else { "s" })
}

/// `t` on one line, cut at `max` characters with an ellipsis.
fn shortened(t: &str, max: usize) -> String {
    let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return one;
    }
    let cut: String = one.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

impl RenderText for Out<OwnerActOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let state = if self.0.recorded {
            "recorded"
        } else {
            "not recorded (plan)"
        };
        let _ = writeln!(out, "{} {state}", act_line(&self.0.act));
    }
}

impl RenderText for Out<CharterOpenOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let c = &self.0;
        let state = if c.recorded { "recorded" } else { "not recorded (plan)" };
        let _ = writeln!(out, "{} {state}", act_line(&c.act));
        let mut line = format!("opened {} in {}", opts.strong(&c.slice.id), c.plan_path);
        if !c.sha.is_empty() {
            let _ = write!(line, ", committed {}", c.sha.chars().take(7).collect::<String>());
        } else if !c.subject.is_empty() {
            let _ = write!(line, ", to commit as {:?}", c.subject);
        }
        let _ = writeln!(out, "{line}");
    }
}

impl RenderText for Out<QueueNote> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "{} ({})", self.0.line, self.0.path);
    }
}

impl RenderText for QueueShowOut {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let _ = writeln!(out, "queue {}", self.0.date);
        for n in &self.0.notes {
            out.push_str(n);
            out.push('\n');
        }
        if let Some(d) = &self.1 {
            let _ = writeln!(
                out,
                "{}",
                opts.dim(&format!(
                    "Notes written before the queue used local time are under {d}: caster queue show --date {d}"
                ))
            );
        }
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<StatusOp>();
    r.add::<NextOp>();
    r.add::<SliceListOp>();
    r.add::<SliceShowOp>();
    r.add::<SliceExplainOp>();
    r.add::<SliceNewOp>();
    r.add::<SessionListOp>();
    r.add::<BudgetOp>();
    r.add::<QuotaOp>();
    r.add::<RecoverOp>();
    r.add::<SpecialistListOp>();
    r.add::<SpecialistShowOp>();
    r.add::<ProofShowOp>();
    r.add::<EvidenceFileOp>();
    r.add::<AskAddOp>();
    r.add::<AskListOp>();
    r.add::<AskAnswerOp>();
    r.add::<AskReleaseOp>();
    r.add::<AskBoardOp>();
    r.add::<DecisionAddOp>();
    r.add::<DecisionListOp>();
    r.add::<OwnerStateOp>();
    r.add::<HoldOp>();
    r.add::<GoOp>();
    r.add::<SignoffOp>();
    r.add::<AllowProtectedOp>();
    r.add::<AttestPrivateOp>();
    r.add::<RequestOp>();
    r.add::<CancelOp>();
    r.add::<CharterOpenOp>();
    r.add::<BaselineAcceptOp>();
    r.add::<MachineOp>();
    r.add::<QueueNoteOp>();
    r.add::<QueueShowOp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(n: usize) -> NextOut {
        let mut out = NextOutput::default();
        out.waiting = (1..=n)
            .map(|i| {
                let mut w = Waiting::default();
                w.id = format!("G1-S{}", i + 1);
                w.stage = Stage::Planned;
                w.on = vec!["G1-S1".to_string()];
                w
            })
            .collect();
        out.into()
    }

    fn text(out: &NextOut, quiet: bool) -> String {
        let mut o = RenderOpts::default();
        o.quiet = quiet;
        let mut t = String::new();
        out.render_text(&mut t, &o);
        t
    }

    #[test]
    fn next_lists_a_few_waiting_slices_and_counts_the_rest() {
        let t = text(&waiting(WAITING_SHOWN + 3), false);
        let lines: Vec<&str> = t.lines().skip_while(|l| !l.starts_with("Waiting")).collect();
        assert_eq!(lines.len(), 1 + WAITING_SHOWN + 1, "{t}");
        assert_eq!(lines[1], "   G1-S2 planned, waits on G1-S1");
        assert_eq!(lines.last().copied(), Some("   +3 more (caster slice list)"));

        let t = text(&waiting(WAITING_SHOWN), false);
        assert!(!t.contains("more"), "{t}");
        assert!(!text(&waiting(2), true).contains("Waiting"), "--quiet leaves them out");

        // The data carries them too, each with its stage and what it waits on; with none, no key at all.
        let json = serde_json::to_value(waiting(1)).unwrap();
        assert_eq!(
            json["waiting"],
            serde_json::json!([{"id": "G1-S2", "stage": "planned", "on": ["G1-S1"]}])
        );
        assert!(serde_json::to_value(waiting(0)).unwrap().get("waiting").is_none());
    }

    #[test]
    fn queue_show_points_at_the_utc_named_file() {
        let mut show = QueueShow::default();
        show.date = "2026-11-15".into();
        show.notes = vec!["- 22:11 look".into()];
        let mut t = String::new();
        TextPlus(show.clone(), Some("2026-11-16".to_string())).render_text(&mut t, &RenderOpts::default());
        assert_eq!(
            t,
            "queue 2026-11-15\n- 22:11 look\nNotes written before the queue used local time are under 2026-11-16: \
             caster queue show --date 2026-11-16\n"
        );
        let json = serde_json::to_value(TextPlus(show.clone(), Some("x".to_string()))).unwrap();
        assert_eq!(json, serde_json::to_value(&show).unwrap(), "the data is the contract's");
    }

    #[test]
    fn slice_show_lists_the_reports_deviations_and_open_items() {
        let mut report = caster_contracts::report::LaneReport::default();
        report.sha = "1111111aaaa".into();
        report.accepted = caster_contracts::report::Accepted::No;
        report.deviations = vec!["skipped\nthe \u{1b}[2Jlexer".into(), " ".into()];
        report.open = vec!["tests".into()];
        let mut d = SliceDetail::default();
        d.row.id = "G1-S1".into();
        d.report = Some(report);
        let mut t = String::new();
        Out(d).render_text(&mut t, &RenderOpts::default());
        let lines: Vec<&str> = t.lines().skip_while(|l| !l.starts_with("  report:")).collect();
        assert_eq!(
            lines,
            [
                "  report: accepted No at 1111111aaaa",
                "    deviation: skipped the ?[2Jlexer",
                "    open: tests"
            ],
            "{t}"
        );
    }
}
