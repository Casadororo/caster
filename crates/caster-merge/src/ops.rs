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
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let r = &self.0;
        let _ = writeln!(
            out,
            "recorded the review of {} at {}: {}, {} undecided",
            opts.strong(&r.id),
            short(&r.sha),
            plural(r.findings as usize, "finding", "findings"),
            r.undecided.len()
        );
    }
}

impl RenderText for Out<ReviewDecideOutput> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let r = &self.0;
        let value = serde_json::to_value(r.decision.value)
            .ok()
            .and_then(|v| v.as_str().map(|s| s.replace('_', "-")))
            .unwrap_or_default();
        let _ = write!(out, "{} finding {}: {}", opts.strong(&r.id), r.n, opts.good(&value));
        if r.undecided.is_empty() {
            let _ = writeln!(out, "; {}", opts.good("every finding decided"));
        } else {
            let n: Vec<String> = r.undecided.iter().map(u32::to_string).collect();
            let _ = writeln!(out, "; {} {}", opts.accent("undecided:"), n.join(", "));
        }
    }
}

impl RenderText for Out<ReviewCheck> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if self.0.rows.is_empty() {
            out.push_str("no reviews recorded\n");
            return;
        }
        for row in &self.0.rows {
            let _ = write!(out, "{} {}", opts.strong(&row.id), opts.dim(short(&row.sha)));
            if row.ok {
                let _ = writeln!(out, " {}", opts.good("ok"));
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
            let _ = writeln!(out, " {}", opts.accent(&why.join("; ")));
        }
    }
}

impl RenderText for Out<ReviewShow> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        let r = &self.0.review;
        match &self.0.digest {
            // The digest's first line as recorded, then its finding lines painted from the review itself.
            Some(d) => {
                let head = d.split_inclusive('\n').next().unwrap_or_default();
                out.push_str(&crate::review::digest_head_painted(head, &r.id, opts));
                out.push_str(&crate::review::digest_findings(r, opts));
            }
            None => out.push_str(&crate::review::detail_text_painted(r, opts)),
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

#[cfg(test)]
mod tests {
    use super::*;

    use caster_contracts::review::{Decision, DecisionValue, Finding, Review, Severity};

    fn review() -> Review {
        let mut r = Review::default();
        r.id = "W1-SIG".into();
        r.sha = "b77e3a6f".into();
        r.reviewer = "sonnet".into();
        let mut must = Finding::default();
        must.n = 1;
        must.severity = Severity::Must;
        must.file = "src/a.rs".into();
        must.line = Some(42);
        must.summary = "compared with ==, not [in] constant time.".into();
        must.decision = Some(Decision::new(DecisionValue::Fix, "cheap"));
        let mut should = Finding::default();
        should.n = 2;
        should.severity = Severity::Should;
        should.file = "tests/api.rs".into();
        should.summary = "a summary that ends like a decision [later]".into();
        r.findings = vec![must, should];
        r
    }

    fn shown(digest: bool, o: &RenderOpts) -> String {
        let mut s = ReviewShow::default();
        s.review = review();
        s.digest = digest.then(|| crate::review::digest(&s.review, 10));
        let mut t = String::new();
        Out(s).render_text(&mut t, o);
        t
    }

    fn strip(t: &str) -> String {
        regex::Regex::new("\u{1b}\\[[0-9;]*m")
            .unwrap()
            .replace_all(t, "")
            .into_owned()
    }

    #[test]
    fn merge_review_text_paints_ids_severities_and_decisions() {
        let plain = RenderOpts::default();
        let mut o = RenderOpts::default();
        o.color = true;
        for digest in [true, false] {
            let p = shown(digest, &plain);
            assert!(!p.contains('\u{1b}'), "no colour, no escapes: {p}");
            let t = shown(digest, &o);
            assert_eq!(strip(&t), p, "colour adds escapes and nothing else");
            let lines: Vec<&str> = t.lines().collect();
            assert!(lines[0].starts_with("\u{1b}[1mW1-SIG\u{1b}[0m "), "{t}");
            let must = lines.iter().find(|l| l.contains("src/a.rs")).unwrap();
            assert!(must.starts_with("\u{1b}[2m1.\u{1b}[0m \u{1b}[31mMUST\u{1b}[0m"), "{t}");
            assert!(
                must.contains("not [in] constant time."),
                "a bracket in the summary stays: {t}"
            );
            assert!(must.contains("\u{1b}[32mfix\u{1b}[0m"), "{t}");
            let should = lines.iter().find(|l| l.contains("tests/api.rs")).unwrap();
            assert!(should.contains("\u{1b}[33mSHOULD\u{1b}[0m"), "{t}");
            assert!(
                should.contains("decision [later]") && !should.contains("\u{1b}[32mlater"),
                "a summary's own [later] is not painted as a decision: {t}"
            );
            assert!(should.contains("\u{1b}[33mundecided\u{1b}[0m"), "{t}");
        }
    }
}
