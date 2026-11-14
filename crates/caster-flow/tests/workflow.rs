//! `workflow render` (architecture §8.3, R-WF-02): the scripts start with the hold and brief-lint preamble and
//! contain no commit, push or message step.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::{WorkflowKind, WorkflowRender};
use caster_contracts::input::WorkflowRenderInput;
use caster_flow::{FORBIDDEN_STEPS, WorkflowRenderOp, forbidden_steps};
use caster_op::Op;
use caster_testkit::FixtureRepo;
use common::{World, config, err};
use serde_json::json;

fn render(w: &World, kind: WorkflowKind, ids: &[&str]) -> Result<WorkflowRender, caster_contracts::CasterError> {
    let mut i = WorkflowRenderInput::default();
    i.kind = kind;
    i.ids = ids.iter().map(|s| (*s).to_string()).collect();
    WorkflowRenderOp::run(&w.ctx(), i).map(|o| o.0)
}

/// The position of `needle` in `script`; panics when it is missing.
fn at(script: &str, needle: &str) -> usize {
    script
        .find(needle)
        .unwrap_or_else(|| panic!("the script lacks {needle:?}:\n{script}"))
}

/// The checks every rendered script passes: no forbidden step, and the preamble's hold and lint checks (which
/// stop the script) come before the first agent that does work.
fn assert_safe(script: &str, first_work: &str) {
    assert_eq!(forbidden_steps(script), Vec::<&str>::new(), "{script}");
    for word in ["git commit", "git push", "SendMessage", "run_in_background"] {
        assert!(FORBIDDEN_STEPS.contains(&word));
    }
    let owner = at(script, "caster owner state --json");
    let lint = at(script, "caster brief lint <ID> --json");
    let hold_stop = at(script, "if (check.hold)");
    let lint_stop = at(script, "if (check.failing.length > 0)");
    let work = at(script, first_work);
    assert!(
        owner < hold_stop && lint < lint_stop,
        "the checks run before they are read"
    );
    assert!(
        hold_stop < work && lint_stop < work,
        "nothing is launched before the checks"
    );
    assert!(
        script.contains("timeout of 600000 ms or less"),
        "foreground commands only"
    );
}

#[test]
fn workflow_template_has_no_commit() {
    let repo = FixtureRepo::new("main").config(&config()).brief("G1-S1").brief("G1-S2");
    let w = World::new(repo);
    let s2_brief = w.repo.head();
    let s1_brief = w.repo.sha("HEAD~1");

    // lanes: one lane per slice from its committed brief, with the lane contract in workflow mode.
    let r = render(&w, WorkflowKind::Lanes, &["G1-S1", "G1-S2", "G1-S1"]).expect("render lanes");
    assert_eq!(r.ids, vec!["G1-S1".to_string(), "G1-S2".to_string()]);
    assert_safe(&r.script, "phase('Build')");
    for (id, sha) in [("G1-S1", &s1_brief), ("G1-S2", &s2_brief)] {
        let header = format!("Slice {id}. Brief docs/process/briefs/{id}.md (sha {sha})");
        assert!(r.script.contains(&header), "{header} missing:\n{}", r.script);
    }
    assert!(
        r.script.contains("nobody answers questions mid-run"),
        "the workflow-mode contract"
    );
    assert!(r.script.contains("isolation: 'worktree'"));

    // --out writes the same script.
    let out = w.repo.scratch().join("wf").join("lanes.js");
    let mut i = WorkflowRenderInput::default();
    i.kind = WorkflowKind::Lanes;
    i.ids = vec!["G1-S1".into()];
    i.out = Some(out.clone());
    let written = WorkflowRenderOp::run(&w.ctx(), i).expect("render to a file").0;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), written.script);
    assert!(written.out.is_some());

    // review-fix: a packet-only review for one slice, decided fixes in a lane worktree for the other.
    let reviews = w.ops.join("reviews");
    std::fs::create_dir_all(&reviews).unwrap();
    let packet = json!({"id": "G1-S1", "prompt": "Review G1-S1 blind: claims only.", "prompt_sha256": ""});
    std::fs::write(reviews.join("g1-s1.packet.json"), packet.to_string()).unwrap();
    let wt = w.worktree("G1-S2");
    std::fs::write(wt.join("x.txt"), "x\n").unwrap();
    w.git_in(&wt, &["add", "x.txt"]);
    w.git_in(
        &wt,
        &[
            "commit",
            "-q",
            "--no-verify",
            "-m",
            "G1-S2: lane work",
            "-m",
            "Caster-Slice: G1-S2\nCaster-Stage: lane",
        ],
    );
    let review = json!({
        "id": "G1-S2", "sha": "0000000", "verdict": "merge_with_fixes",
        "findings": [
            {"n": 1, "severity": "MUST", "lens": "tests", "file": "x.txt", "line": 1,
             "summary": "x is untested", "fix": "add a test", "decision": {"value": "fix", "reason": "cheap"}},
            {"n": 2, "severity": "NICE", "lens": "docs", "file": "y.txt",
             "summary": "y", "fix": "z", "decision": {"value": "later", "reason": "later"}}
        ]
    });
    std::fs::write(reviews.join("g1-s2.json"), review.to_string()).unwrap();
    let r = render(&w, WorkflowKind::ReviewFix, &["G1-S1", "G1-S2"]).expect("render review-fix");
    assert_safe(&r.script, "await pipeline(");
    assert!(r.script.contains("Review G1-S1 blind: claims only."));
    assert!(
        r.script.contains("x.txt:1 — x is untested. Fix: add a test"),
        "{}",
        r.script
    );
    assert!(!r.script.contains("y.txt"), "only FIX decisions are applied");
    assert!(
        r.script.contains(&wt.to_string_lossy().replace('\\', "/")),
        "{}",
        r.script
    );

    // Refusals: an uncommitted brief, a slice with nothing to review, no IDs.
    assert_eq!(
        err(render(&w, WorkflowKind::Lanes, &["G1-S3"])).code,
        ErrorCode::BriefUncommitted
    );
    assert_eq!(
        err(render(&w, WorkflowKind::ReviewFix, &["G1-S3"])).code,
        ErrorCode::ReviewMissing
    );
    assert_eq!(err(render(&w, WorkflowKind::Lanes, &[])).code, ErrorCode::Usage);
}

#[test]
fn workflow_forbidden_steps_are_detected() {
    assert_eq!(forbidden_steps("agent('x')\n"), Vec::<&str>::new());
    assert_eq!(forbidden_steps("bash('git commit -m x')"), vec!["git commit"]);
    assert_eq!(
        forbidden_steps("tool('SendMessage'); run('caster push')"),
        vec!["caster push", "SendMessage"]
    );
}
