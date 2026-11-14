//! Goldens of the ops' text forms (architecture §17), from fixed outputs.

use caster_contracts::flow::{
    MergeAbort, MergePlan, MergePlanRow, MergeResult, MergeStage, PrivateCheck, PushResult, ReviewPacket,
};
use caster_contracts::review::{
    Decision, DecisionValue, Finding, LensScore, Review, ReviewCheck, ReviewCheckRow, ReviewDecideOutput,
    ReviewRecordOutput, ReviewShow, Severity, Verdict,
};
use caster_merge::Out;
use caster_op::{RenderOpts, RenderText};

const SHA: &str = "9c1e2d4aa0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5";
const BASE: &str = "4be1c07aa0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5";

fn text<T>(out: T) -> String
where
    Out<T>: RenderText,
{
    let mut s = String::new();
    Out(out).render_text(&mut s, &RenderOpts::default());
    s
}

fn finding(n: u32, severity: Severity, d: Option<DecisionValue>) -> Finding {
    let mut f = Finding::default();
    f.n = n;
    f.severity = severity;
    f.lens = "correctness".into();
    f.file = format!("src/f{n}.rs");
    f.line = Some(10 * n);
    f.summary = format!("Finding number {n}");
    f.evidence = "the diff shows it".into();
    f.fix = format!("Handle case {n}.");
    f.decision = d.map(|v| Decision::new(v, format!("reason {n}")));
    f
}

fn review() -> Review {
    let mut r = Review::default();
    r.id = "G1-S2".into();
    r.sha = SHA.into();
    r.reviewer = "sonnet".into();
    r.lenses = vec![LensScore::new("correctness", 8), LensScore::new("tests", 6)];
    r.verdict = Verdict::MergeWithFixes;
    r.confirmed = "Parsing goes through main.".into();
    r.findings = vec![
        finding(1, Severity::Must, Some(DecisionValue::Fix)),
        finding(2, Severity::Should, None),
        finding(3, Severity::Nice, Some(DecisionValue::Later)),
    ];
    r.also = vec!["Docs could mention the limit.".into()];
    r
}

#[test]
fn merge_text_renders_golden() {
    let mut s = String::new();

    let mut p = ReviewPacket::default();
    p.id = "G1-S2".into();
    p.sha = SHA.into();
    p.prompt = "Blind review of G1-S2 at 9c1e2d4.\n".into();
    s.push_str("== review packet\n");
    s.push_str(&text(p));

    let mut rec = ReviewRecordOutput::default();
    rec.id = "G1-S2".into();
    rec.sha = SHA.into();
    rec.findings = 3;
    rec.undecided = vec![1, 2, 3];
    s.push_str("== review record\n");
    s.push_str(&text(rec));

    let mut dec = ReviewDecideOutput::default();
    dec.id = "G1-S2".into();
    dec.n = 2;
    dec.decision = Decision::new(DecisionValue::NoChange, "by design");
    dec.undecided = vec![3];
    s.push_str("== review decide\n");
    s.push_str(&text(dec.clone()));
    dec.undecided.clear();
    s.push_str(&text(dec));

    let mut ok = ReviewCheckRow::default();
    ok.id = "G1-S1".into();
    ok.sha = BASE.into();
    ok.ok = true;
    let mut bad = ReviewCheckRow::default();
    bad.id = "G1-S2".into();
    bad.sha = SHA.into();
    bad.undecided = vec![2];
    bad.stale = true;
    let mut check = ReviewCheck::default();
    check.rows = vec![ok, bad];
    s.push_str("== review check\n");
    s.push_str(&text(check));
    s.push_str(&text(ReviewCheck::default()));

    let mut show = ReviewShow::default();
    show.review = review();
    s.push_str("== review show\n");
    s.push_str(&text(show.clone()));
    show.digest = Some(caster_merge::review::digest(&show.review, 10));
    s.push_str("== review show --digest\n");
    s.push_str(&text(show));

    let mut ready = MergePlanRow::default();
    ready.id = "G1-S2".into();
    ready.ready = true;
    ready.commits = vec![SHA.into()];
    let mut blocked = MergePlanRow::default();
    blocked.id = "G1-S3".into();
    blocked.blockers = vec!["no review recorded".into(), "brief not committed on main".into()];
    let mut plan = MergePlan::default();
    plan.rows = vec![ready, blocked];
    s.push_str("== merge plan\n");
    s.push_str(&text(plan));

    let mut stage = MergeStage::default();
    stage.id = "G1-S2".into();
    stage.picked = vec![BASE.into(), SHA.into()];
    stage.regen_clean = true;
    stage.fix_list = vec![finding(1, Severity::Must, Some(DecisionValue::Fix))];
    s.push_str("== merge stage\n");
    s.push_str(&text(stage.clone()));
    stage.fix_list.clear();
    stage.regen_clean = false;
    s.push_str(&text(stage));

    let mut res = MergeResult::default();
    res.id = "G1-S2".into();
    res.subject = "G1-S2 merged (claude 9c1e2d4): Parse the config file".into();
    res.status_line =
        "- 2026-11-01 G1-S2 merged (claude 9c1e2d4): Parse the config file. Review 14/20; 1 fixed, 1 later.".into();
    s.push_str("== merge finish --plan\n");
    s.push_str(&text(res.clone()));
    res.sha = BASE.into();
    s.push_str("== merge finish\n");
    s.push_str(&text(res));

    let mut ab = MergeAbort::default();
    ab.id = "G1-S2".into();
    s.push_str("== merge abort\n");
    s.push_str(&text(ab.clone()));
    ab.restored = true;
    s.push_str(&text(ab));

    let mut private = PrivateCheck::default();
    private.mode = "verify".into();
    private.private = true;
    private.via = "cache".into();
    let mut push = PushResult::default();
    push.remote = "origin".into();
    push.branch = "main".into();
    push.from = BASE.into();
    push.to = SHA.into();
    push.fast_forward = true;
    push.private = private;
    s.push_str("== push --plan\n");
    s.push_str(&text(push.clone()));
    push.pushed = true;
    s.push_str("== push\n");
    s.push_str(&text(push.clone()));
    push.pushed = false;
    push.from = SHA.into();
    s.push_str("== push, up to date\n");
    s.push_str(&text(push.clone()));
    push.from.clear();
    s.push_str("== push --plan, new branch\n");
    s.push_str(&text(push));

    insta::assert_snapshot!(s);
}
