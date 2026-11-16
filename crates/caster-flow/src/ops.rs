//! The ops of this crate (architecture §8.2): brief, lane, gate, accept and workflow render.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2); the bodies live in the
//! modules of this crate, and each `Output` has a compact text rendering (one fact per line).

use caster_contracts::CasterError;
use caster_contracts::flow::{
    AcceptanceResult, BriefCommitOutput, BriefLint, BriefNewOutput, BriefShow, GateInstallOutput, GateLast, GateRecord,
    GateResult, GateRunOutput, LaneCleanOutput, LaneCommitOutput, LanePlan, LaneSetupOutput, StepTiming, WorkflowKind,
    WorkflowRender,
};
use caster_contracts::input::{
    AcceptInput, BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput, GateCheckInput, GateInstallInput,
    GateLastInput, GateRunInput, GateWaitInput, LaneCleanInput, LaneCommitInput, LaneListInput, LanePlanInput,
    LaneReportInput, LaneSetupInput, LaneShowInput, WorkflowRenderInput,
};
use caster_contracts::report::{LaneReportOutput, LaneShow};
use caster_contracts::state::LaneList;
use caster_io::fsx::human_bytes;
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText};
use std::fmt::Write as _;

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster brief new` (writes the repository): write a brief skeleton for a slice.
pub struct BriefNewOp;

impl Op for BriefNewOp {
    const NAME: &'static str = "brief.new";
    const CLI: &'static [&'static str] = &["brief", "new"];
    const FAMILY: Family = Family::Brief;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Write a brief skeleton for a slice";
    const DATA_CONTRACT: &'static str = "caster.brief.new/1";
    type Input = BriefNewInput;
    type Output = Out<BriefNewOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::brief::new_op(ctx, input).map(Into::into)
    }
}

/// `caster brief lint` (reads): lint briefs (BR001 to BR009, PLACEHOLDER).
pub struct BriefLintOp;

impl Op for BriefLintOp {
    const NAME: &'static str = "brief.lint";
    const CLI: &'static [&'static str] = &["brief", "lint"];
    const FAMILY: Family = Family::Brief;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Lint briefs (BR001 to BR009, PLACEHOLDER)";
    const DATA_CONTRACT: &'static str = "caster.brief.lint/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("brief_lint", McpFamily::Core, McpMeta::LANE_ROLES));
    type Input = BriefLintInput;
    type Output = Out<BriefLint>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::brief::lint_op(ctx, input).map(Into::into)
    }
}

/// `caster brief show` (reads): show a committed brief, or one of its sections.
pub struct BriefShowOp;

impl Op for BriefShowOp {
    const NAME: &'static str = "brief.show";
    const CLI: &'static [&'static str] = &["brief", "show"];
    const FAMILY: Family = Family::Brief;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show a committed brief, or one of its sections";
    const DATA_CONTRACT: &'static str = "caster.brief.show/1";
    type Input = BriefShowInput;
    type Output = Out<BriefShow>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::brief::show_op(ctx, input).map(Into::into)
    }
}

/// `caster brief commit` (writes the repository): commit briefs on the integration branch.
pub struct BriefCommitOp;

impl Op for BriefCommitOp {
    const NAME: &'static str = "brief.commit";
    const CLI: &'static [&'static str] = &["brief", "commit"];
    const FAMILY: Family = Family::Brief;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Commit briefs on the integration branch";
    const DATA_CONTRACT: &'static str = "caster.brief.commit/1";
    type Input = BriefCommitInput;
    type Output = Out<BriefCommitOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::brief::commit_op(ctx, input).map(Into::into)
    }
}

/// `caster lane plan` (reads): the exact Agent launch for a slice.
pub struct LanePlanOp;

impl Op for LanePlanOp {
    const NAME: &'static str = "lane.plan";
    const CLI: &'static [&'static str] = &["lane", "plan"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The exact Agent launch for a slice";
    const DATA_CONTRACT: &'static str = "caster.lane.plan/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("lane_plan", McpFamily::Core, McpMeta::ORCHESTRATOR_ROLES));
    type Input = LanePlanInput;
    type Output = Out<LanePlan>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::plan_op(ctx, input).map(Into::into)
    }
}

/// `caster lane setup` (writes the repository): prepare a lane worktree and record its slice ID.
pub struct LaneSetupOp;

impl Op for LaneSetupOp {
    const NAME: &'static str = "lane.setup";
    const CLI: &'static [&'static str] = &["lane", "setup"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Prepare a lane worktree and record its slice ID";
    const DATA_CONTRACT: &'static str = "caster.lane.setup/1";
    type Input = LaneSetupInput;
    type Output = Out<LaneSetupOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::setup_op(ctx, input).map(Into::into)
    }
}

/// `caster lane commit` (writes the repository): commit a lane through the main root's gate.
pub struct LaneCommitOp;

impl Op for LaneCommitOp {
    const NAME: &'static str = "lane.commit";
    const CLI: &'static [&'static str] = &["lane", "commit"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Commit a lane through the main root's gate";
    const DATA_CONTRACT: &'static str = "caster.lane.commit/1";
    type Input = LaneCommitInput;
    type Output = Out<LaneCommitOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::commit_op(ctx, input).map(Into::into)
    }
}

/// `caster lane report` (writes the ops dir): record a lane report.
pub struct LaneReportOp;

impl Op for LaneReportOp {
    const NAME: &'static str = "lane.report";
    const CLI: &'static [&'static str] = &["lane", "report"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Record a lane report";
    const DATA_CONTRACT: &'static str = "caster.lane.report/1";
    type Input = LaneReportInput;
    type Output = Out<LaneReportOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::report_op(ctx, input).map(Into::into)
    }
}

/// `caster lane show` (reads): show a slice's recorded lane report.
pub struct LaneShowOp;

impl Op for LaneShowOp {
    const NAME: &'static str = "lane.show";
    const CLI: &'static [&'static str] = &["lane", "show"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show a slice's recorded lane report";
    const DATA_CONTRACT: &'static str = "caster.lane.show/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "lane_report",
        McpFamily::Core,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = LaneShowInput;
    type Output = Out<LaneShow>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::show_op(ctx, input).map(Into::into)
    }
}

/// `caster lane list` (reads): list the lanes and their worktrees.
pub struct LaneListOp;

impl Op for LaneListOp {
    const NAME: &'static str = "lane.list";
    const CLI: &'static [&'static str] = &["lane", "list"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the lanes and their worktrees";
    const DATA_CONTRACT: &'static str = "caster.lane.list/1";
    type Input = LaneListInput;
    type Output = Out<LaneList>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::list_op(ctx, input).map(Into::into)
    }
}

/// `caster lane clean` (writes the repository): remove the worktrees of merged lanes.
pub struct LaneCleanOp;

impl Op for LaneCleanOp {
    const NAME: &'static str = "lane.clean";
    const CLI: &'static [&'static str] = &["lane", "clean"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Remove the worktrees of merged lanes";
    const DATA_CONTRACT: &'static str = "caster.lane.clean/1";
    type Input = LaneCleanInput;
    type Output = Out<LaneCleanOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::lane::clean_op(ctx, input).map(Into::into)
    }
}

/// `caster gate run` (writes the ops dir): run the gate and record the result.
pub struct GateRunOp;

impl Op for GateRunOp {
    const NAME: &'static str = "gate.run";
    const CLI: &'static [&'static str] = &["gate", "run"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Run the gate and record the result";
    const DATA_CONTRACT: &'static str = "caster.gate.run/1";
    type Input = GateRunInput;
    type Output = Out<GateRunOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::gate::run_op(ctx, input).map(Into::into)
    }
}

/// `caster gate wait` (reads): wait for a detached gate, up to 540 s per call.
pub struct GateWaitOp;

impl Op for GateWaitOp {
    const NAME: &'static str = "gate.wait";
    const CLI: &'static [&'static str] = &["gate", "wait"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Wait for a detached gate, up to 540 s per call";
    const DATA_CONTRACT: &'static str = "caster.gate.run/1";
    type Input = GateWaitInput;
    type Output = Out<GateRunOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::gate::wait_op(ctx, input).map(Into::into)
    }
}

/// `caster gate last` (reads): the last gate record for a tree.
pub struct GateLastOp;

impl Op for GateLastOp {
    const NAME: &'static str = "gate.last";
    const CLI: &'static [&'static str] = &["gate", "last"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "The last gate record for a tree";
    const DATA_CONTRACT: &'static str = "caster.gate.last/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("gate_last", McpFamily::Core, McpMeta::LANE_ROLES));
    type Input = GateLastInput;
    type Output = Out<GateLast>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::gate::last_op(ctx, input).map(Into::into)
    }
}

/// `caster gate install` (writes the repository): generate the git hooks.
pub struct GateInstallOp;

impl Op for GateInstallOp {
    const NAME: &'static str = "gate.install";
    const CLI: &'static [&'static str] = &["gate", "install"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Generate the git hooks";
    const DATA_CONTRACT: &'static str = "caster.gate.install/1";
    type Input = GateInstallInput;
    type Output = Out<GateInstallOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::hooks::install_op(ctx, input).map(Into::into)
    }
}

/// `caster gate check` (reads): check the installed git hooks.
pub struct GateCheckOp;

impl Op for GateCheckOp {
    const NAME: &'static str = "gate.check";
    const CLI: &'static [&'static str] = &["gate", "check"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Check the installed git hooks";
    const DATA_CONTRACT: &'static str = "caster.gate.install/1";
    type Input = GateCheckInput;
    type Output = Out<GateInstallOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::hooks::check_op(ctx, input).map(Into::into)
    }
}

/// `caster accept` (writes the ops dir): run a committed brief's acceptance lines.
pub struct AcceptOp;

impl Op for AcceptOp {
    const NAME: &'static str = "accept";
    const CLI: &'static [&'static str] = &["accept"];
    const FAMILY: Family = Family::Gate;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Run a committed brief's acceptance lines";
    const DATA_CONTRACT: &'static str = "caster.accept/1";
    type Input = AcceptInput;
    type Output = Out<AcceptanceResult>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::accept::accept_op(ctx, input).map(Into::into)
    }
}

/// `caster workflow render` (reads): render a Workflow script for a chain of slices.
pub struct WorkflowRenderOp;

impl Op for WorkflowRenderOp {
    const NAME: &'static str = "workflow.render";
    const CLI: &'static [&'static str] = &["workflow", "render"];
    const FAMILY: Family = Family::Lane;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Render a Workflow script for a chain of slices";
    const DATA_CONTRACT: &'static str = "caster.workflow.render/1";
    type Input = WorkflowRenderInput;
    type Output = Out<WorkflowRender>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::workflow::render_op(ctx, input).map(Into::into)
    }
}

fn sha7(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

fn ensure_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn gate_line(r: &GateRecord) -> String {
    let result = if r.result == GateResult::Pass { "pass" } else { "fail" };
    let mut line = format!(
        "{result} {} tree {} in {} s ({})",
        crate::gate::mode_word(r.mode),
        sha7(&r.tree),
        r.seconds,
        r.ts.format("%Y-%m-%d %H:%M:%SZ")
    );
    if r.dirty {
        line.push_str("; not recorded: the worktree differed from the index");
    }
    line
}

fn step_lines(out: &mut String, steps: &[StepTiming]) {
    for s in steps {
        let mark = if s.ok { "ok" } else { "FAIL" };
        let _ = writeln!(out, "  {mark} {:.1} s: {}", s.seconds, s.name);
    }
}

impl RenderText for Out<BriefNewOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let mode = serde_json::to_value(self.mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "wrote {} ({mode} brief of {}, executor {})",
            self.path, self.id, self.executor
        );
    }
}

impl RenderText for Out<BriefLint> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let mut bad = 0;
        for b in &self.briefs {
            if b.findings.is_empty() {
                if !opts.quiet {
                    let words = format!("({} words)", b.words);
                    let _ = writeln!(out, "{} {} {}", opts.strong(&b.id), opts.good("ok"), opts.dim(&words));
                }
                continue;
            }
            bad += 1;
            let count = format!("{} finding(s)", b.findings.len());
            let _ = writeln!(
                out,
                "{}: {} in {}",
                opts.strong(&b.id),
                opts.alarm(&count),
                opts.dim(&b.path)
            );
            for f in &b.findings {
                match f.line {
                    Some(l) => {
                        let at = format!("line {l}:");
                        let _ = writeln!(out, "  {} {} {}", opts.accent(&f.rule), opts.dim(&at), f.message);
                    }
                    None => {
                        let _ = writeln!(out, "  {}: {}", opts.accent(&f.rule), f.message);
                    }
                }
            }
        }
        if self.briefs.is_empty() {
            out.push_str("no briefs\n");
        } else if bad > 0 {
            let summary = format!("{bad} of {} brief(s) have findings", self.briefs.len());
            let _ = writeln!(out, "{}", opts.alarm(&summary));
        }
    }
}

impl RenderText for Out<BriefShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        out.push_str(&self.text);
        ensure_newline(out);
    }
}

impl RenderText for Out<BriefCommitOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.sha.is_empty() {
            let _ = writeln!(out, "would commit: {}", self.subject);
        } else {
            let _ = writeln!(out, "{} {}", sha7(&self.sha), self.subject);
        }
    }
}

impl RenderText for Out<LanePlan> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if !opts.quiet {
            let _ = writeln!(out, "agent: {}", self.agent);
            let _ = writeln!(out, "brief: {} at {}", self.brief_path, sha7(&self.brief_commit));
            let _ = writeln!(out, "base: {}", sha7(&self.base));
            if !self.picks.is_empty() {
                let picks: Vec<&str> = self.picks.iter().map(|p| sha7(p)).collect();
                let _ = writeln!(out, "picks: {}", picks.join(", "));
            }
            if let Some(r) = &self.resume {
                let _ = writeln!(out, "resume: {r}");
            }
            for w in &self.warnings {
                let _ = writeln!(out, "warning: {w}");
            }
            out.push_str("prompt:\n");
        }
        out.push_str(&self.prompt);
        ensure_newline(out);
    }
}

impl RenderText for Out<LaneSetupOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        match &self.id {
            Some(id) => {
                let _ = writeln!(out, "lane {} ({id})", self.dir);
            }
            None => {
                let _ = writeln!(out, "lane {}", self.dir);
            }
        }
        step_lines(out, &self.steps);
        for d in &self.linked {
            let _ = writeln!(out, "  linked {d}");
        }
        for d in &self.copied {
            let _ = writeln!(out, "  copied {d}");
        }
        for w in &self.warnings {
            let _ = writeln!(out, "warning: {w}");
        }
    }
}

impl RenderText for Out<LaneCommitOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.sha.is_empty() {
            let _ = writeln!(out, "would commit: {}", self.subject);
            return;
        }
        let _ = writeln!(out, "{} {}", sha7(&self.sha), self.subject);
        if let Some(g) = &self.gate {
            let _ = writeln!(out, "gate: {}", gate_line(g));
        }
    }
}

impl RenderText for Out<LaneReportOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let verb = if self.recorded { "recorded" } else { "would record" };
        let _ = writeln!(out, "{verb} the report of {}", self.id);
        for p in &self.problems {
            let _ = writeln!(out, "  problem: {p}");
        }
    }
}

impl RenderText for Out<LaneShow> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        match &self.report {
            Some(r) => {
                for line in caster_formats::report::render(r).lines() {
                    out.push_str(&report_line_painted(line, opts));
                    out.push('\n');
                }
            }
            None => {
                let _ = writeln!(out, "{}: no report recorded", opts.strong(&self.id));
            }
        }
        if let Some(at) = self.recorded_at {
            let at = format!("recorded {}", at.format("%Y-%m-%d %H:%M:%SZ"));
            let _ = writeln!(out, "{}", opts.dim(&at));
        }
    }
}

/// One `Key: value` line of a lane report in the CLI palette: the key faint, the slice strong, the verdict and the
/// gate green when they passed, red when they failed, the accent for a partial verdict and for open items and
/// deviations. Other lines stay as they are.
fn report_line_painted(line: &str, opts: &RenderOpts) -> String {
    let Some((key, value)) = line.split_once(':') else {
        return line.to_string();
    };
    let v = value.trim();
    let first = v.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let painted = match key.trim() {
        "Slice" => opts.strong(v),
        "Accepted" => match first.as_str() {
            "yes" => opts.good(v),
            "partly" => opts.accent(v),
            "no" => opts.alarm(v),
            _ => v.to_string(),
        },
        "Gate" => match first.as_str() {
            "passed" => opts.good(v),
            "failed" => opts.alarm(v),
            _ => v.to_string(),
        },
        "Open" | "Deviations" if first != "none" && !v.is_empty() => opts.accent(v),
        _ => v.to_string(),
    };
    let key = format!("{}:", key);
    if v.is_empty() {
        opts.dim(&key)
    } else {
        format!("{} {painted}", opts.dim(&key))
    }
}

impl RenderText for Out<LaneList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.lanes.is_empty() {
            out.push_str("no lanes\n");
        }
        for l in &self.lanes {
            let state = if l.state.is_empty() { "-" } else { l.state.as_str() };
            let _ = writeln!(
                out,
                "{} {state} {} {}",
                l.id.as_deref().unwrap_or("-"),
                l.branch.as_deref().unwrap_or("-"),
                l.worktree.as_deref().unwrap_or("-")
            );
        }
    }
}

impl RenderText for Out<LaneCleanOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        for r in &self.removed {
            let _ = writeln!(out, "removed {r}");
        }
        for k in &self.kept {
            let _ = writeln!(out, "kept {k}");
        }
        if self.removed.is_empty() && self.kept.is_empty() {
            out.push_str("no lane worktrees\n");
        }
        for c in &self.caches {
            let _ = writeln!(
                out,
                "cache {} ({}): {}",
                c.path,
                opts.strong(&c.id),
                human_bytes(c.bytes)
            );
        }
        for c in &self.caches_kept {
            let why = c.reason.as_deref().unwrap_or("kept");
            let _ = writeln!(out, "kept cache {} ({}): {}", c.path, c.id, opts.alarm(why));
        }
        if !self.caches.is_empty() {
            let _ = writeln!(
                out,
                "{} build cache(s) of merged slices, {}",
                self.caches.len(),
                opts.good(&human_bytes(self.cache_bytes))
            );
        }
    }
}

impl RenderText for Out<GateRunOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        match (&self.record, &self.run) {
            (Some(r), _) => {
                let _ = writeln!(out, "gate {}", gate_line(r));
            }
            (None, Some(run)) => {
                let _ = writeln!(out, "gate running: {run}");
            }
            (None, None) => {}
        }
        if opts.quiet {
            return;
        }
        if self.steps.len() > 1 {
            step_lines(out, &self.steps);
        }
        for e in &self.explain {
            let _ = writeln!(out, "  {e}");
        }
        if let Some(l) = &self.log {
            let _ = writeln!(out, "log: {l}");
        }
    }
}

impl RenderText for Out<GateLast> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        match &self.record {
            Some(r) => {
                let _ = writeln!(out, "{}", gate_line(r));
            }
            None => {
                let _ = writeln!(out, "tree {}: no gate record for the current verify", sha7(&self.tree));
            }
        }
    }
}

impl RenderText for Out<GateInstallOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "hooks: {}", self.hooks.join(", "));
        if !self.chained.is_empty() {
            let _ = writeln!(out, "chained: {}", self.chained.join(", "));
        }
        if self.lfs {
            out.push_str("lfs: the hooks delegate to git lfs\n");
        }
        for f in &self.findings {
            let _ = writeln!(out, "finding: {f}");
        }
        if self.ok {
            out.push_str("ok\n");
        }
    }
}

impl RenderText for Out<AcceptanceResult> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        for r in &self.runs {
            let mark = if r.denied.is_some() {
                "REFUSED"
            } else if r.ok {
                "ok"
            } else if r.exit.is_none() && r.tail.is_empty() {
                "checked"
            } else {
                "FAIL"
            };
            let _ = writeln!(
                out,
                "{mark} line {} ({:.1} s): {}",
                r.check.line, r.seconds, r.check.text
            );
            if let Some(why) = &r.denied {
                let _ = writeln!(out, "    {why}");
            }
            if !r.ok {
                for l in r.tail.lines() {
                    let _ = writeln!(out, "    {l}");
                }
            }
        }
        let verdict = if self.ok { "accepted" } else { "not accepted" };
        let _ = writeln!(out, "{} {verdict} (brief {})", self.id, sha7(&self.brief_commit));
    }
}

impl RenderText for Out<WorkflowRender> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        match &self.out {
            Some(path) => {
                let kind = if self.kind == WorkflowKind::ReviewFix {
                    "review-fix"
                } else {
                    "lanes"
                };
                let _ = writeln!(out, "wrote {path} ({kind} workflow for {})", self.ids.join(", "));
            }
            None => {
                out.push_str(&self.script);
                ensure_newline(out);
            }
        }
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<BriefNewOp>();
    r.add::<BriefLintOp>();
    r.add::<BriefShowOp>();
    r.add::<BriefCommitOp>();
    r.add::<LanePlanOp>();
    r.add::<LaneSetupOp>();
    r.add::<LaneCommitOp>();
    r.add::<LaneReportOp>();
    r.add::<LaneShowOp>();
    r.add::<LaneListOp>();
    r.add::<LaneCleanOp>();
    r.add::<GateRunOp>();
    r.add::<GateWaitOp>();
    r.add::<GateLastOp>();
    r.add::<GateInstallOp>();
    r.add::<GateCheckOp>();
    r.add::<AcceptOp>();
    r.add::<WorkflowRenderOp>();
}
