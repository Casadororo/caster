//! The ops of this crate (architecture §8.2): state, economy, recovery, questions, decisions, owner acts, queue.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies are
//! slice A2's; until then each `Output` renders as JSON text.

use crate::StatusOutput;
use caster_contracts::CasterError;
use caster_contracts::economy::{Budget, QuotaOutput};
use caster_contracts::input::{
    AllowProtectedInput, AskAddInput, AskAnswerInput, AskBoardInput, AskListInput, AttestPrivateInput, BudgetInput,
    DecisionAddInput, DecisionListInput, GoInput, HoldInput, NextInput, OwnerStateInput, QueueNoteInput,
    QueueShowInput, QuotaInput, RecoverInput, SessionListInput, SignoffInput, SliceExplainInput, SliceListInput,
    SliceNewInput, SliceShowInput, StatusInput,
};
use caster_contracts::owner::{
    AskAdd, AskAnswer, AskBoard, AskList, DecisionAdd, DecisionList, OwnerActOutput, QueueNote, QueueShow,
};
use caster_contracts::session::SessionList;
use caster_contracts::state::{
    NextOutput, OwnerState, RecoverOutput, SliceDetail, SliceList, SliceNewOutput, StageExplain,
};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};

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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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
    type Output = Out<NextOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
    }
}

/// `caster ask add` (writes the ops dir): add a question for the owner.
pub struct AskAddOp;

impl Op for AskAddOp {
    const NAME: &'static str = "ask.add";
    const CLI: &'static [&'static str] = &["ask", "add"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Add a question for the owner";
    const DATA_CONTRACT: &'static str = "caster.ask.add/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("ask_add", McpFamily::Owner, McpMeta::ORCHESTRATOR_ROLES));
    type Input = AskAddInput;
    type Output = Out<AskAdd>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
    }
}

/// `caster hold` (an owner act): put work on hold (owner act).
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
    }
}

/// `caster go` (an owner act): lift the hold (owner act).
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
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
    type Output = Out<QueueShow>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A2")
    }
}

// Placeholder text renderings: JSON until slice A2 writes the compact text forms.

impl RenderText for Out<NextOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SliceList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SliceDetail> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<StageExplain> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SliceNewOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SessionList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<Budget> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<QuotaOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<RecoverOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<AskAdd> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<AskList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<AskAnswer> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<AskBoard> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<DecisionAdd> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<DecisionList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<OwnerState> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<OwnerActOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<QueueNote> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<QueueShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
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
    r.add::<AskAddOp>();
    r.add::<AskListOp>();
    r.add::<AskAnswerOp>();
    r.add::<AskBoardOp>();
    r.add::<DecisionAddOp>();
    r.add::<DecisionListOp>();
    r.add::<OwnerStateOp>();
    r.add::<HoldOp>();
    r.add::<GoOp>();
    r.add::<SignoffOp>();
    r.add::<AllowProtectedOp>();
    r.add::<AttestPrivateOp>();
    r.add::<QueueNoteOp>();
    r.add::<QueueShowOp>();
}
