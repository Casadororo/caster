//! The brief-to-lane flow on a FixtureRepo with a bare origin: brief new, lint and commit; lane plan; a lane
//! worktree set up; the hooks installed; a lane commit through the generated pre-commit hook; the report.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::{BriefMode, GateResult};
use caster_contracts::input::{
    BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput, GateCheckInput, GateInstallInput, GateLastInput,
    LaneCleanInput, LaneCommitInput, LaneListInput, LanePlanInput, LaneReportInput, LaneSetupInput, LaneShowInput,
};
use caster_flow::{
    BriefCommitOp, BriefLintOp, BriefNewOp, BriefShowOp, GateCheckOp, GateInstallOp, GateLastOp, LaneCleanOp,
    LaneCommitOp, LaneListOp, LanePlanOp, LaneReportOp, LaneSetupOp, LaneShowOp, verify_command,
};
use caster_op::{Op, RenderOpts, RenderText};
use common::{ID, World, code, config, err};

fn brief_new(w: &World, id: &str) -> caster_contracts::flow::BriefNewOutput {
    let mut i = BriefNewInput::default();
    i.id = id.into();
    i.mode = BriefMode::Full;
    BriefNewOp::run(&w.ctx(), i).expect("brief new").0
}

fn brief_commit(
    w: &World,
    ids: &[&str],
) -> Result<caster_contracts::flow::BriefCommitOutput, caster_contracts::CasterError> {
    let mut i = BriefCommitInput::default();
    i.ids = ids.iter().map(|s| (*s).to_string()).collect();
    i.summary = "brief the slice".into();
    BriefCommitOp::run(&w.ctx(), i).map(|o| o.0)
}

fn lane_plan(w: &World, id: &str) -> Result<caster_contracts::flow::LanePlan, caster_contracts::CasterError> {
    let mut i = LanePlanInput::default();
    i.id = id.into();
    LanePlanOp::run(&w.ctx(), i).map(|o| o.0)
}

fn text<T: RenderText>(o: &T) -> String {
    let mut s = String::new();
    o.render_text(&mut s, &RenderOpts::default());
    s
}

#[test]
fn lane_flow_from_brief_to_gated_commit() {
    let w = World::with_config(&config());
    let w = World::new(w.repo.push());

    // brief new writes a skeleton the lint refuses, so brief commit refuses it too.
    let new = brief_new(&w, ID);
    assert_eq!(new.path, "docs/process/briefs/G1-S1.md");
    assert!(w.root().join(&new.path).is_file());
    assert_eq!(code(brief_commit(&w, &[ID])), ErrorCode::BriefLint);
    assert_eq!(code(lane_plan(&w, ID)), ErrorCode::BriefUncommitted);

    // A complete brief lints clean and commits on the integration branch.
    w.repo.write(&new.path, &caster_testkit::brief_text(ID));
    let mut li = BriefLintInput::default();
    li.id = Some(ID.into());
    let lint = BriefLintOp::run(&w.ctx(), li).expect("brief lint").0;
    assert!(lint.ok, "{lint:?}");
    let committed = brief_commit(&w, &[ID]).expect("brief commit");
    assert_eq!(committed.sha, w.repo.head());
    assert_eq!(w.repo.subject("HEAD"), committed.subject);
    assert!(w.repo.trailers("HEAD").contains(&("Caster-Slice".into(), ID.into())));
    assert_eq!(
        code(brief_commit(&w, &[ID])),
        ErrorCode::Usage,
        "nothing left to commit"
    );

    let mut si = BriefShowInput::default();
    si.id = ID.into();
    si.section = Some("Goal".into());
    let shown = BriefShowOp::run(&w.ctx(), si).expect("brief show").0;
    assert!(shown.text.contains("Add the fixture file"), "{}", shown.text);
    assert_eq!(shown.commit.as_deref(), Some(committed.sha.as_str()));

    // The plan names the committed brief and the integration head, and the contract's first line.
    let plan = lane_plan(&w, ID).expect("lane plan");
    assert_eq!(plan.brief_commit, committed.sha);
    assert_eq!(plan.base, w.repo.head());
    assert_eq!(plan.agent, "caster:lane");
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let first = plan.prompt.lines().next().unwrap_or_default();
    assert!(
        first.starts_with(&format!(
            "Slice {ID}. Brief docs/process/briefs/{ID}.md (sha {}",
            committed.sha
        )),
        "{first}"
    );
    assert!(
        text(
            &LanePlanOp::run(&w.ctx(), {
                let mut i = LanePlanInput::default();
                i.id = ID.into();
                i
            })
            .unwrap()
        )
        .contains("prompt:")
    );

    // An uncommitted edit of the brief is a warning; lanes read the committed copy.
    w.repo
        .write(&plan.brief_path, &format!("{}\nmore\n", caster_testkit::brief_text(ID)));
    let warned = lane_plan(&w, ID).expect("lane plan");
    assert!(
        warned.warnings.iter().any(|x| x.starts_with("W_BRIEF_DIRTY")),
        "{:?}",
        warned.warnings
    );
    w.repo.git(&["checkout", "--", &plan.brief_path]);

    // The lane worktree: setup records the slice, runs the setup step.
    let wt = w.worktree(ID);
    let mut setup = LaneSetupInput::default();
    setup.id = Some(ID.into());
    let set = LaneSetupOp::run(&w.ctx_at(&wt), setup).expect("lane setup").0;
    assert_eq!(set.id.as_deref(), Some(ID));
    assert_eq!(set.steps.len(), 1);
    assert!(set.steps[0].ok);
    let mut main_setup = LaneSetupInput::default();
    main_setup.id = Some(ID.into());
    assert_eq!(
        code(LaneSetupOp::run(&w.ctx(), main_setup)),
        ErrorCode::Usage,
        "not in the main checkout"
    );
    let lanes = LaneListOp::run(&w.ctx(), LaneListInput::default())
        .expect("lane list")
        .0;
    assert!(
        lanes.lanes.iter().any(|l| l.id.as_deref() == Some(ID)),
        "{:?}",
        lanes.lanes
    );

    // Without the hooks, lane commit refuses: the commit would skip the gate.
    w.repo.write("unused.txt", "");
    std::fs::remove_file(w.root().join("unused.txt")).unwrap();
    std::fs::write(wt.join("src.txt"), "lane work\n").unwrap();
    let mut ci = LaneCommitInput::default();
    ci.id = ID.into();
    ci.summary = "add the fixture file".into();
    assert_eq!(
        code(LaneCommitOp::run(&w.ctx_at(&wt), ci.clone())),
        ErrorCode::GateMissing
    );

    // gate install, then gate check: the hooks match once core.hooksPath points at them.
    let installed = GateInstallOp::run(&w.ctx(), GateInstallInput::default())
        .expect("gate install")
        .0;
    assert!(installed.ok);
    assert!(installed.hooks.iter().any(|h| h == "pre-commit"));
    assert!(installed.hooks.iter().any(|h| h == "pre-push"));
    let check = GateCheckOp::run(&w.ctx(), GateCheckInput::default())
        .expect("gate check")
        .0;
    assert!(!check.ok);
    assert!(
        check.findings.iter().any(|f| f.contains("core.hooksPath")),
        "{:?}",
        check.findings
    );
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let check = GateCheckOp::run(&w.ctx(), GateCheckInput::default())
        .expect("gate check")
        .0;
    assert!(check.ok, "{:?}", check.findings);

    // lane commit: the generated pre-commit runs the gate and records the pass for the committed tree.
    let lc = LaneCommitOp::run(&w.ctx_at(&wt), ci).expect("lane commit").0;
    let head = w.git_in(&wt, &["rev-parse", "HEAD"]);
    assert_eq!(lc.sha, head);
    let tree = w.git_in(&wt, &["rev-parse", "HEAD^{tree}"]);
    let gate = lc.gate.clone().expect("a gate pass for the commit");
    assert_eq!(gate.result, GateResult::Pass);
    assert_eq!(gate.tree, tree);
    let cfg = w.ctx().project.unwrap().config.clone();
    assert_eq!(
        gate.verify_sha8,
        caster_io::gatelog::verify_digest(&verify_command(&cfg.gate.verify))
    );
    let subject = w.git_in(&wt, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, lc.subject);
    let trailers = w.git_in(&wt, &["log", "-1", "--format=%(trailers:only,unfold)"]);
    assert!(trailers.contains(&format!("Caster-Slice: {ID}")), "{trailers}");
    assert!(text(&caster_flow::Out(lc.clone())).contains("gate: pass"));
    let mut again = LaneCommitInput::default();
    again.id = ID.into();
    again.summary = "nothing".into();
    assert_eq!(
        code(LaneCommitOp::run(&w.ctx_at(&wt), again)),
        ErrorCode::Usage,
        "nothing to commit"
    );

    // gate last in the lane sees the pass for the committed tree.
    let last = GateLastOp::run(&w.ctx_at(&wt), GateLastInput::default())
        .expect("gate last")
        .0;
    assert_eq!(last.tree, tree);
    assert_eq!(last.record.map(|r| r.result), Some(GateResult::Pass));

    // The lane commit on the main checkout's protected branch is refused.
    std::fs::write(w.root().join("main.txt"), "x\n").unwrap();
    let mut on_main = LaneCommitInput::default();
    on_main.id = ID.into();
    on_main.summary = "on main".into();
    assert_eq!(code(LaneCommitOp::run(&w.ctx(), on_main)), ErrorCode::PolicyDenied);
    std::fs::remove_file(w.root().join("main.txt")).unwrap();

    // The report: parsed leniently, recorded, shown.
    let report = w.repo.scratch().join("report.txt");
    std::fs::write(
        &report,
        format!(
            "Done.\n\nSlice: {ID}\nCommit: {}\nAccepted: yes\nChanged: src.txt (+1 -0)\nNumbers: none\n\
             Deviations: none\nOpen: none\nGate: passed full 1s\n",
            &head[..7]
        ),
    )
    .unwrap();
    let mut ri = LaneReportInput::default();
    ri.id = ID.into();
    ri.file = Some(report);
    let rep = LaneReportOp::run(&w.ctx_at(&wt), ri).expect("lane report").0;
    assert!(rep.recorded);
    let mut shi = LaneShowInput::default();
    shi.id = ID.into();
    let show = LaneShowOp::run(&w.ctx(), shi).expect("lane show").0;
    assert!(show.report.is_some());
    let mut missing = LaneShowInput::default();
    missing.id = "G1-S9".into();
    assert_eq!(code(LaneShowOp::run(&w.ctx(), missing)), ErrorCode::NotFound);

    // lane clean needs --merged and keeps an unmerged lane.
    assert_eq!(
        code(LaneCleanOp::run(&w.ctx(), LaneCleanInput::default())),
        ErrorCode::Usage
    );
    let mut cl = LaneCleanInput::default();
    cl.merged = true;
    let cleaned = LaneCleanOp::run(&w.ctx(), cl).expect("lane clean").0;
    assert!(cleaned.removed.is_empty(), "{cleaned:?}");
    assert!(wt.is_dir());
    let _ = err(brief_commit(&w, &[]));
}

#[test]
fn lane_report_over_the_ledger_line_limit_is_an_invalid_report_under_plan_too() {
    let w = World::with_config(&config());
    let w = World::new(w.repo.push());
    // Ten valid lines, about 7 KB: within the line count, over what one ledger line holds.
    let long = "x".repeat(900);
    let report = w.repo.scratch().join("long-report.txt");
    std::fs::write(
        &report,
        format!(
            "Slice: {ID}\nCommit: none\nAccepted: yes\nChanged: {long}\nNumbers: {long}\nDeviations: {long}\n\
             Open: {long}\nGate: passed full 1s {long}\n"
        ),
    )
    .unwrap();
    for plan in [true, false] {
        let mut ri = LaneReportInput::default();
        ri.id = ID.into();
        ri.file = Some(report.clone());
        let mut ctx = w.ctx();
        ctx.opts.plan = plan;
        let e = LaneReportOp::run(&ctx, ri).unwrap_err();
        assert_eq!(e.code, ErrorCode::ReportInvalid, "plan {plan}: {}", e.message);
        assert!(e.message.contains("4096-byte limit"), "{}", e.message);
    }
}
