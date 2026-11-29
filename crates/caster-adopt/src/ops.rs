//! The ops of this crate (architecture §8.2): init, setup, uninstall, rollback and adopt commit, and the owner's
//! `specialist hire` (docs/design/specialists.md §6.1).
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2); the bodies live in the
//! modules of this crate.

use crate::ui;
use caster_contracts::CasterError;
use caster_contracts::adopt::{
    AdoptCommitOutput, InitOutput, RollbackOutput, SetupOutput, SpecialistHireOutput, TxnAction, UninstallOutput,
};
use caster_contracts::input::{
    AdoptCommitInput, InitInput, RollbackInput, SetupInput, SpecialistHireInput, UninstallInput,
};
use caster_op::{Ctx, Effect, Family, Op, Registry, RenderOpts, RenderText};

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

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::init::run(ctx, input).map(Out)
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

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::setup::run(ctx, input).map(Out)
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

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::uninstall::run(ctx, input).map(Out)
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

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::rollback::run(ctx, input).map(Out)
    }
}

/// `caster adopt commit` (writes the repository): one commit of the adoption's files on the integration branch,
/// through the gate.
pub struct AdoptCommitOp;

impl Op for AdoptCommitOp {
    const NAME: &'static str = "adopt.commit";
    const CLI: &'static [&'static str] = &["adopt", "commit"];
    const FAMILY: Family = Family::Adopt;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Commit the files init wrote on the integration branch, through the gate";
    const DATA_CONTRACT: &'static str = "caster.adopt.commit/1";
    type Input = AdoptCommitInput;
    type Output = Out<AdoptCommitOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::commit::run(ctx, input).map(Out)
    }
}

/// `caster specialist hire <ID>` (an owner act, specialists §6.1): validate the draft in `build/hire/<ID>/`, show the
/// diff, write the config block and the directory, commit them on the integration branch and record the act. No
/// MCP tool.
pub struct SpecialistHireOp;

impl Op for SpecialistHireOp {
    const NAME: &'static str = "specialist.hire";
    const CLI: &'static [&'static str] = &["specialist", "hire"];
    const FAMILY: Family = Family::Owner;
    const EFFECT: Effect = Effect::Owner;
    const ABOUT: &'static str =
        "Hire a specialist from build/hire/<ID>: write its config block and directory, commit, record the act";
    const DATA_CONTRACT: &'static str = "caster.specialist.hire/1";
    type Input = SpecialistHireInput;
    type Output = Out<SpecialistHireOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::hire_act::run(ctx, input).map(Out)
    }
}

// Text forms: compact by default (architecture §8.1); a plan that was not applied shows its unified diffs.

impl RenderText for Out<InitOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let o = &self.0;
        out.push_str(&format!("init: preset {}", o.preset));
        if o.lfs {
            out.push_str(", Git LFS delegated");
        }
        out.push('\n');
        if !o.verify.is_empty() {
            out.push_str(&format!("gate: {}\n", o.verify));
        }
        if o.bootstrap {
            out.push_str("the bootstrap gate passes until you set gate.verify in caster.toml\n");
        }
        for m in &o.chained {
            out.push_str(&format!("chained: {m}\n"));
        }
        ui::plan_text(&o.plan, out, o.result.is_none() && ui::show_diffs(opts));
        ui::result_text(
            &o.plan,
            o.result.as_ref(),
            out,
            "re-run with --yes to apply, or answer y on a terminal",
        );
        if o.result.is_some() && cfg!(windows) {
            // Windows records no executable bit by itself, and git elsewhere ignores a hook committed without one.
            let hooks: Vec<&str> = o
                .plan
                .steps
                .iter()
                .filter(|s| {
                    matches!(s.action, TxnAction::Create | TxnAction::Replace) && s.diff.contains("\n+#!/bin/sh")
                })
                .map(|s| s.path.as_str())
                .collect();
            if !hooks.is_empty() {
                out.push_str(&format!(
                    "commit the hooks executable: git add --chmod=+x {}\n",
                    hooks.join(" ")
                ));
            }
        }
    }
}

impl RenderText for Out<SetupOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let o = &self.0;
        out.push_str(&format!("setup: plugin {}\n", o.plugin_mode));
        // The materialised plugin is summarised, not diffed: it is the embedded tree, copied.
        ui::plan_text_summarised(&o.plan, out, o.result.is_none() && ui::show_diffs(opts));
        ui::result_text(
            &o.plan,
            o.result.as_ref(),
            out,
            "re-run with --yes to apply, or answer y on a terminal",
        );
        match &o.plugin {
            Some(p) => out.push_str(&format!("plugin: {}@{} {}\n", p.name, p.marketplace, p.version)),
            None if o.plugin_mode != "none" => out.push_str("plugin: not installed\n"),
            None => {}
        }
        out.push_str(&format!("ops dir: {}\nuser config: {}\n", o.ops_dir, o.user_config));
    }
}

impl RenderText for Out<UninstallOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let o = &self.0;
        out.push_str(&format!("uninstall: scope {}\n", o.scope));
        ui::plan_text_summarised(&o.plan, out, o.result.is_none() && ui::show_diffs(opts));
        ui::result_text(
            &o.plan,
            o.result.as_ref(),
            out,
            "re-run with --yes to remove, or answer y on a terminal",
        );
    }
}

impl RenderText for Out<RollbackOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let o = &self.0;
        match &o.result {
            Some(r) => out.push_str(&format!(
                "rolled back transaction {}: {} path(s) restored\n",
                r.id,
                r.applied.len()
            )),
            None => {
                ui::txn_list_text(&o.transactions, out);
                if !o.listed && o.transactions.len() == 1 {
                    out.push_str("nothing restored: re-run with --yes, or answer y on a terminal\n");
                }
            }
        }
    }
}

impl RenderText for Out<AdoptCommitOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let o = &self.0;
        if o.committed {
            out.push_str(&format!("committed {} on {}: {}\n", short(&o.sha), o.branch, o.subject));
        } else if o.paths.is_empty() {
            out.push_str(&format!(
                "nothing to commit on {}: the adoption's files are committed\n",
                o.branch
            ));
            return;
        } else {
            out.push_str(&format!("would commit on {}: {}\n", o.branch, o.subject));
        }
        for p in &o.paths {
            out.push_str(&format!("  {p}\n"));
        }
    }
}

impl RenderText for Out<SpecialistHireOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let o = &self.0;
        out.push_str(&format!("hire {} (template {}) from {}\n", o.id, o.template, o.draft));
        if !o.from_template.is_empty() {
            out.push_str(&format!("from the template: {}\n", o.from_template.join(", ")));
        }
        ui::plan_text(&o.plan, out, o.result.is_none() && ui::show_diffs(opts));
        ui::result_text(
            &o.plan,
            o.result.as_ref(),
            out,
            "re-run with --yes to hire, or answer y on a terminal",
        );
        if o.sha.is_empty() {
            out.push_str(&format!("would commit on {}: {}\n", o.branch, o.subject));
        } else if o.resumed {
            out.push_str(&format!(
                "committed earlier as {} on {}, with no hire act: {}\n",
                short(&o.sha),
                o.branch,
                o.subject
            ));
        } else {
            out.push_str(&format!("committed {} on {}: {}\n", short(&o.sha), o.branch, o.subject));
        }
        let verb = if o.recorded { "opened" } else { "would open" };
        for s in &o.slices {
            out.push_str(&format!("{verb} {} {}", s.id, s.title));
            if !s.depends.is_empty() {
                out.push_str(&format!(" (after {})", s.depends.join(", ")));
            }
            out.push('\n');
        }
        if !o.plan_sha.is_empty() {
            out.push_str(&format!(
                "committed {} on {}: {}\n",
                short(&o.plan_sha),
                o.branch,
                o.plan_subject
            ));
        } else if !o.plan_subject.is_empty() && !o.recorded {
            out.push_str(&format!("would commit on {}: {}\n", o.branch, o.plan_subject));
        }
        if o.recorded {
            out.push_str(&format!("recorded: hire {}\n", o.id));
        }
    }
}

/// The first 7 characters of a SHA.
fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<InitOp>();
    r.add::<SetupOp>();
    r.add::<UninstallOp>();
    r.add::<RollbackOp>();
    r.add::<AdoptCommitOp>();
    r.add::<SpecialistHireOp>();
}
