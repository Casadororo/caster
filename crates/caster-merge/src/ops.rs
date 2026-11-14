//! The ops of this crate (architecture §8.2): review, merge and push.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies live in
//! [`crate::review`], [`crate::merge`] and [`crate::push`]; this file holds the declarations and the compact text
//! forms.

use caster_contracts::CasterError;
use caster_contracts::flow::{MergeAbort, MergePlan, MergeResult, MergeStage, PushResult, ReviewPacket};
use caster_contracts::input::{
    MergeAbortInput, MergeFinishInput, MergePlanInput, MergeStageInput, PushInput, ReviewCheckInput, ReviewDecideInput,
    ReviewPacketInput, ReviewRecordInput, ReviewShowInput,
};
use caster_contracts::review::{ReviewCheck, ReviewDecideOutput, ReviewRecordOutput, ReviewShow};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText};
use std::fmt::Write as _;

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster review packet` (writes the ops dir): build a review packet (claims only) and record its hash.
pub struct ReviewPacketOp;

impl Op for ReviewPacketOp {
    const NAME: &'static str = "review.packet";
    const CLI: &'static [&'static str] = &["review", "packet"];
    const FAMILY: Family = Family::Review;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Build a review packet (claims only) and record its hash";
    const DATA_CONTRACT: &'static str = "caster.review.packet/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "review_packet",
        McpFamily::Review,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = ReviewPacketInput;
    type Output = Out<ReviewPacket>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::review::packet(ctx, input).map(Out)
    }
}

/// `caster review record` (writes the ops dir): record a review.
pub struct ReviewRecordOp;

impl Op for ReviewRecordOp {
    const NAME: &'static str = "review.record";
    const CLI: &'static [&'static str] = &["review", "record"];
    const FAMILY: Family = Family::Review;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Record a review";
    const DATA_CONTRACT: &'static str = "caster.review.record/1";
    type Input = ReviewRecordInput;
    type Output = Out<ReviewRecordOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::review::record(ctx, input).map(Out)
    }
}

/// `caster review decide` (writes the ops dir): decide a finding: fix, no-change or later.
pub struct ReviewDecideOp;

impl Op for ReviewDecideOp {
    const NAME: &'static str = "review.decide";
    const CLI: &'static [&'static str] = &["review", "decide"];
    const FAMILY: Family = Family::Review;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Decide a finding: fix, no-change or later";
    const DATA_CONTRACT: &'static str = "caster.review.decide/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("decide", McpFamily::Review, McpMeta::ORCHESTRATOR_ROLES));
    type Input = ReviewDecideInput;
    type Output = Out<ReviewDecideOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::review::decide(ctx, input).map(Out)
    }
}

/// `caster review check` (reads): check that every finding is decided.
pub struct ReviewCheckOp;

impl Op for ReviewCheckOp {
    const NAME: &'static str = "review.check";
    const CLI: &'static [&'static str] = &["review", "check"];
    const FAMILY: Family = Family::Review;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Check that every finding is decided";
    const DATA_CONTRACT: &'static str = "caster.review.check/1";
    type Input = ReviewCheckInput;
    type Output = Out<ReviewCheck>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::review::check(ctx, input).map(Out)
    }
}

/// `caster review show` (reads): show a review, or its digest.
pub struct ReviewShowOp;

impl Op for ReviewShowOp {
    const NAME: &'static str = "review.show";
    const CLI: &'static [&'static str] = &["review", "show"];
    const FAMILY: Family = Family::Review;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show a review, or its digest";
    const DATA_CONTRACT: &'static str = "caster.review.show/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "review_digest",
        McpFamily::Review,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = ReviewShowInput;
    type Output = Out<ReviewShow>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::review::show(ctx, input).map(Out)
    }
}

/// `caster merge plan` (reads): plan merges: order, conflicts and readiness.
pub struct MergePlanOp;

impl Op for MergePlanOp {
    const NAME: &'static str = "merge.plan";
    const CLI: &'static [&'static str] = &["merge", "plan"];
    const FAMILY: Family = Family::Merge;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Plan merges: order, conflicts and readiness";
    const DATA_CONTRACT: &'static str = "caster.merge.plan/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new(
        "merge_plan",
        McpFamily::Admin,
        McpMeta::ORCHESTRATOR_ROLES,
    ));
    type Input = MergePlanInput;
    type Output = Out<MergePlan>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::merge::plan(ctx, input).map(Out)
    }
}

/// `caster merge stage` (writes the repository): stage a slice's merge in the integration worktree.
pub struct MergeStageOp;

impl Op for MergeStageOp {
    const NAME: &'static str = "merge.stage";
    const CLI: &'static [&'static str] = &["merge", "stage"];
    const FAMILY: Family = Family::Merge;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Stage a slice's merge in the integration worktree";
    const DATA_CONTRACT: &'static str = "caster.merge.stage/1";
    type Input = MergeStageInput;
    type Output = Out<MergeStage>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::merge::stage(ctx, input).map(Out)
    }
}

/// `caster merge finish` (writes the repository): finish a staged merge: acceptance, gate and commit.
pub struct MergeFinishOp;

impl Op for MergeFinishOp {
    const NAME: &'static str = "merge.finish";
    const CLI: &'static [&'static str] = &["merge", "finish"];
    const FAMILY: Family = Family::Merge;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Finish a staged merge: acceptance, gate and commit";
    const DATA_CONTRACT: &'static str = "caster.merge.finish/1";
    type Input = MergeFinishInput;
    type Output = Out<MergeResult>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::merge::finish(ctx, input).map(Out)
    }
}

/// `caster merge abort` (writes the repository): abort a staged merge.
pub struct MergeAbortOp;

impl Op for MergeAbortOp {
    const NAME: &'static str = "merge.abort";
    const CLI: &'static [&'static str] = &["merge", "abort"];
    const FAMILY: Family = Family::Merge;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Abort a staged merge";
    const DATA_CONTRACT: &'static str = "caster.merge.abort/1";
    type Input = MergeAbortInput;
    type Output = Out<MergeAbort>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::merge::abort(ctx, input).map(Out)
    }
}

/// `caster push` (writes the remote): push the integration branch once every check holds.
pub struct PushOp;

impl Op for PushOp {
    const NAME: &'static str = "push";
    const CLI: &'static [&'static str] = &["push"];
    const FAMILY: Family = Family::Merge;
    const EFFECT: Effect = Effect::Remote;
    const ABOUT: &'static str = "Push the integration branch once every check holds";
    const DATA_CONTRACT: &'static str = "caster.push/1";
    type Input = PushInput;
    type Output = Out<PushResult>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::push::push(ctx, input).map(Out)
    }
}

// Text renderings: compact, facts only (architecture §8.1). Agents use `--json`.

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl RenderText for Out<ReviewPacket> {
    /// The packet's prompt, verbatim: the exact text a reviewer is launched with.
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        out.push_str(&self.0.prompt);
        if !self.0.prompt.ends_with('\n') {
            out.push('\n');
        }
    }
}

impl RenderText for Out<ReviewRecordOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let r = &self.0;
        let _ = writeln!(
            out,
            "recorded the review of {} at {}: {}, {} undecided",
            r.id,
            short(&r.sha),
            plural(r.findings as usize, "finding", "findings"),
            r.undecided.len()
        );
    }
}

impl RenderText for Out<ReviewDecideOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let r = &self.0;
        let value = serde_json::to_value(r.decision.value)
            .ok()
            .and_then(|v| v.as_str().map(|s| s.replace('_', "-")))
            .unwrap_or_default();
        let _ = write!(out, "{} finding {}: {value}", r.id, r.n);
        if r.undecided.is_empty() {
            out.push_str("; every finding decided\n");
        } else {
            let n: Vec<String> = r.undecided.iter().map(u32::to_string).collect();
            let _ = writeln!(out, "; undecided: {}", n.join(", "));
        }
    }
}

impl RenderText for Out<ReviewCheck> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.0.rows.is_empty() {
            out.push_str("no reviews recorded\n");
            return;
        }
        for row in &self.0.rows {
            let _ = write!(out, "{} {}", row.id, short(&row.sha));
            if row.ok {
                out.push_str(" ok\n");
                continue;
            }
            let mut why = Vec::new();
            if !row.undecided.is_empty() {
                let n: Vec<String> = row.undecided.iter().map(u32::to_string).collect();
                why.push(format!("undecided {}", n.join(", ")));
            }
            if row.stale {
                why.push("stale: the lane moved after the review".to_string());
            }
            let _ = writeln!(out, " {}", why.join("; "));
        }
    }
}

impl RenderText for Out<ReviewShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        match &self.0.digest {
            Some(d) => out.push_str(d),
            None => out.push_str(&crate::review::detail_text(&self.0.review)),
        }
    }
}

impl RenderText for Out<MergePlan> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        for row in &self.0.rows {
            if row.ready {
                let _ = writeln!(
                    out,
                    "{} ready: {}",
                    row.id,
                    plural(row.commits.len(), "commit", "commits")
                );
            } else {
                let _ = writeln!(out, "{} blocked: {}", row.id, row.blockers.join("; "));
            }
        }
    }
}

impl RenderText for Out<MergeStage> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let s = &self.0;
        let _ = writeln!(
            out,
            "staged {}: {} picked; regen {}",
            s.id,
            plural(s.picked.len(), "commit", "commits"),
            if s.regen_clean { "clean" } else { "not clean" }
        );
        if s.fix_list.is_empty() {
            out.push_str("FIX: none\n");
            return;
        }
        out.push_str("FIX:\n");
        for f in &s.fix_list {
            let _ = writeln!(out, "  {}", crate::review::finding_line(f));
            if !f.fix.trim().is_empty() {
                let _ = writeln!(out, "     fix: {}", f.fix.trim());
            }
        }
    }
}

impl RenderText for Out<MergeResult> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let m = &self.0;
        if m.sha.is_empty() {
            let _ = writeln!(out, "would merge {}: {}", m.id, m.subject);
        } else {
            let _ = writeln!(out, "merged {} as {}: {}", m.id, short(&m.sha), m.subject);
        }
        if !m.status_line.is_empty() {
            let _ = writeln!(out, "{}", m.status_line);
        }
    }
}

impl RenderText for Out<MergeAbort> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.0.restored {
            let _ = writeln!(
                out,
                "aborted the merge of {}; the integration worktree is clean",
                self.0.id
            );
        } else {
            let _ = writeln!(out, "no staged merge of {} was restored", self.0.id);
        }
    }
}

impl RenderText for Out<PushResult> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let p = &self.0;
        let from = if p.from.is_empty() { "(new)" } else { short(&p.from) };
        if !p.pushed && p.from == p.to {
            let _ = write!(out, "{} is up to date on {} at {}", p.branch, p.remote, short(&p.to));
        } else {
            let verb = if p.pushed { "pushed" } else { "would push" };
            let _ = write!(out, "{verb} {} to {}: {from}..{}", p.branch, p.remote, short(&p.to));
        }
        let _ = writeln!(out, " (private: {} via {})", p.private.mode, p.private.via);
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<ReviewPacketOp>();
    r.add::<ReviewRecordOp>();
    r.add::<ReviewDecideOp>();
    r.add::<ReviewCheckOp>();
    r.add::<ReviewShowOp>();
    r.add::<MergePlanOp>();
    r.add::<MergeStageOp>();
    r.add::<MergeFinishOp>();
    r.add::<MergeAbortOp>();
    r.add::<PushOp>();
}
