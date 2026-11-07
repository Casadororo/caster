//! The ops of this crate (architecture §8.2): init, setup, uninstall, rollback and up.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies are
//! slice A5's; until then each `Output` renders as JSON text.

use caster_contracts::CasterError;
use caster_contracts::adopt::{InitOutput, RollbackOutput, SetupOutput, UninstallOutput, UpOutput};
use caster_contracts::input::{InitInput, RollbackInput, SetupInput, UninstallInput, UpInput};
use caster_op::{Ctx, Effect, Family, Op, Registry, RenderOpts, RenderText, render_json};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster init` (writes the repository): adopt caster in this repository, as one transaction.
pub struct InitOp;

impl Op for InitOp {
    const NAME: &'static str = "init";
    const CLI: &'static [&'static str] = &["init"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Adopt caster in this repository, as one transaction";
    const DATA_CONTRACT: &'static str = "caster.init/1";
    type Input = InitInput;
    type Output = Out<InitOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A5")
    }
}

/// `caster setup` (writes the machine): write the user config and the ops dir, and install the plugin.
pub struct SetupOp;

impl Op for SetupOp {
    const NAME: &'static str = "setup";
    const CLI: &'static [&'static str] = &["setup"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Write the user config and the ops dir, and install the plugin";
    const DATA_CONTRACT: &'static str = "caster.setup/1";
    type Input = SetupInput;
    type Output = Out<SetupOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A5")
    }
}

/// `caster uninstall` (writes the machine): remove exactly what init or setup added.
pub struct UninstallOp;

impl Op for UninstallOp {
    const NAME: &'static str = "uninstall";
    const CLI: &'static [&'static str] = &["uninstall"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Remove exactly what init or setup added";
    const DATA_CONTRACT: &'static str = "caster.uninstall/1";
    type Input = UninstallInput;
    type Output = Out<UninstallOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A5")
    }
}

/// `caster rollback` (writes the machine): restore a journaled transaction, or list them.
pub struct RollbackOp;

impl Op for RollbackOp {
    const NAME: &'static str = "rollback";
    const CLI: &'static [&'static str] = &["rollback"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Restore a journaled transaction, or list them";
    const DATA_CONTRACT: &'static str = "caster.rollback/1";
    type Input = RollbackInput;
    type Output = Out<RollbackOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A5")
    }
}

/// `caster up` (an owner act): start the orchestrator as a background session (owner act).
pub struct UpOp;

impl Op for UpOp {
    const NAME: &'static str = "up";
    const CLI: &'static [&'static str] = &["up"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str = "Start the orchestrator as a background session (owner act)";
    const DATA_CONTRACT: &'static str = "caster.up/1";
    type Input = UpInput;
    type Output = Out<UpOutput>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A5")
    }
}

// Placeholder text renderings: JSON until slice A5 writes the compact text forms.

impl RenderText for Out<InitOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SetupOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<UninstallOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<RollbackOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<UpOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<InitOp>();
    r.add::<SetupOp>();
    r.add::<UninstallOp>();
    r.add::<RollbackOp>();
    r.add::<UpOp>();
}
