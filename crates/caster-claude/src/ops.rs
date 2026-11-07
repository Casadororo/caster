//! The ops of this crate (architecture §8.2): measure.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies are
//! slice F5's; until then each `Output` renders as JSON text.

use caster_contracts::CasterError;
use caster_contracts::input::{MeasureContextInput, MeasureCostInput, MeasureForksInput, MeasureTimelineInput};
use caster_contracts::measure::{CostReport, ForkReport, InitContext, Timeline};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster measure cost` (reads): token cost of transcripts, agents or slices.
pub struct MeasureCostOp;

impl Op for MeasureCostOp {
    const NAME: &'static str = "measure.cost";
    const CLI: &'static [&'static str] = &["measure", "cost"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Token cost of transcripts, agents or slices";
    const DATA_CONTRACT: &'static str = "caster.measure.cost/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("cost", McpFamily::Economy, McpMeta::ORCHESTRATOR_ROLES));
    type Input = MeasureCostInput;
    type Output = Out<CostReport>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("F5")
    }
}

/// `caster measure timeline` (reads): the longest waits of a transcript.
pub struct MeasureTimelineOp;

impl Op for MeasureTimelineOp {
    const NAME: &'static str = "measure.timeline";
    const CLI: &'static [&'static str] = &["measure", "timeline"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The longest waits of a transcript";
    const DATA_CONTRACT: &'static str = "caster.measure.timeline/1";
    type Input = MeasureTimelineInput;
    type Output = Out<Timeline>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("F5")
    }
}

/// `caster measure context` (reads): the context runs start with.
pub struct MeasureContextOp;

impl Op for MeasureContextOp {
    const NAME: &'static str = "measure.context";
    const CLI: &'static [&'static str] = &["measure", "context"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The context runs start with";
    const DATA_CONTRACT: &'static str = "caster.measure.context/1";
    type Input = MeasureContextInput;
    type Output = Out<InitContext>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("F5")
    }
}

/// `caster measure forks` (reads): the forks of a transcript.
pub struct MeasureForksOp;

impl Op for MeasureForksOp {
    const NAME: &'static str = "measure.forks";
    const CLI: &'static [&'static str] = &["measure", "forks"];
    const FAMILY: Family = Family::Measure;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The forks of a transcript";
    const DATA_CONTRACT: &'static str = "caster.measure.forks/1";
    type Input = MeasureForksInput;
    type Output = Out<ForkReport>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("F5")
    }
}

// Placeholder text renderings: JSON until slice F5 writes the compact text forms.

impl RenderText for Out<CostReport> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<Timeline> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<InitContext> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ForkReport> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<MeasureCostOp>();
    r.add::<MeasureTimelineOp>();
    r.add::<MeasureContextOp>();
    r.add::<MeasureForksOp>();
}
