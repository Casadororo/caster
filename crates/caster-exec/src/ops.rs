//! The ops of this crate (architecture §8.2): executor and run.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies are
//! slice A1's; until then each `Output` renders as JSON text.

use caster_contracts::CasterError;
use caster_contracts::exec::{
    ExecutorClone, ExecutorFetch, ExecutorInstall, ExecutorList, ExecutorRuns, RunSummary, SmokeResult,
};
use caster_contracts::input::{
    ExecutorCloneInput, ExecutorFetchInput, ExecutorInstallInput, ExecutorListInput, ExecutorRunsInput,
    ExecutorSmokeInput, RunInput,
};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster executor list` (reads): list the configured executors.
pub struct ExecutorListOp;

impl Op for ExecutorListOp {
    const NAME: &'static str = "executor.list";
    const CLI: &'static [&'static str] = &["executor", "list"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the configured executors";
    const DATA_CONTRACT: &'static str = "caster.executor.list/1";
    type Input = ExecutorListInput;
    type Output = Out<ExecutorList>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster executor runs` (reads): list executor runs.
pub struct ExecutorRunsOp;

impl Op for ExecutorRunsOp {
    const NAME: &'static str = "executor.runs";
    const CLI: &'static [&'static str] = &["executor", "runs"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List executor runs";
    const DATA_CONTRACT: &'static str = "caster.executor.runs/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("runs", McpFamily::Admin, McpMeta::ORCHESTRATOR_ROLES));
    type Input = ExecutorRunsInput;
    type Output = Out<ExecutorRuns>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster executor clone` (writes the machine): create or refresh an executor's sandboxed clone.
pub struct ExecutorCloneOp;

impl Op for ExecutorCloneOp {
    const NAME: &'static str = "executor.clone";
    const CLI: &'static [&'static str] = &["executor", "clone"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Create or refresh an executor's sandboxed clone";
    const DATA_CONTRACT: &'static str = "caster.executor.clone/1";
    type Input = ExecutorCloneInput;
    type Output = Out<ExecutorClone>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster executor install` (writes the machine): install the guard and the config block in an executor's home.
pub struct ExecutorInstallOp;

impl Op for ExecutorInstallOp {
    const NAME: &'static str = "executor.install";
    const CLI: &'static [&'static str] = &["executor", "install"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Install the guard and the config block in an executor's home";
    const DATA_CONTRACT: &'static str = "caster.executor.install/1";
    type Input = ExecutorInstallInput;
    type Output = Out<ExecutorInstall>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster executor smoke` (reads): check an executor's login and its guard.
pub struct ExecutorSmokeOp;

impl Op for ExecutorSmokeOp {
    const NAME: &'static str = "executor.smoke";
    const CLI: &'static [&'static str] = &["executor", "smoke"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Check an executor's login and its guard";
    const DATA_CONTRACT: &'static str = "caster.executor.smoke/1";
    type Input = ExecutorSmokeInput;
    type Output = Out<SmokeResult>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster executor fetch` (writes the repository): fetch an executor's branch into the primary.
pub struct ExecutorFetchOp;

impl Op for ExecutorFetchOp {
    const NAME: &'static str = "executor.fetch";
    const CLI: &'static [&'static str] = &["executor", "fetch"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Fetch an executor's branch into the primary";
    const DATA_CONTRACT: &'static str = "caster.executor.fetch/1";
    type Input = ExecutorFetchInput;
    type Output = Out<ExecutorFetch>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

/// `caster run` (writes the ops dir): run a slice on an executor, in the foreground.
pub struct RunOp;

impl Op for RunOp {
    const NAME: &'static str = "run";
    const CLI: &'static [&'static str] = &["run"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Run a slice on an executor, in the foreground";
    const DATA_CONTRACT: &'static str = "caster.run/1";
    type Input = RunInput;
    type Output = Out<RunSummary>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A1")
    }
}

// Placeholder text renderings: JSON until slice A1 writes the compact text forms.

impl RenderText for Out<ExecutorList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ExecutorRuns> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ExecutorClone> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ExecutorInstall> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SmokeResult> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ExecutorFetch> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<RunSummary> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<ExecutorListOp>();
    r.add::<ExecutorRunsOp>();
    r.add::<ExecutorCloneOp>();
    r.add::<ExecutorInstallOp>();
    r.add::<ExecutorSmokeOp>();
    r.add::<ExecutorFetchOp>();
    r.add::<RunOp>();
}
