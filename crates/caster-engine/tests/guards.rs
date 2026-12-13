//! The engine's guards (E1b review): an action is left to the owner only after failures in a row, a merge the
//! engine did not stage is never touched, cleanups touch only the engine's own lanes and are retried, an agent
//! step is written before its agent starts, the status card shows the engine's running steps, and step IDs count
//! per day.

mod common;

use caster_contracts::config::ProjectConfig;
use caster_contracts::engine::{StepAgent, StepKind, StepRecord, StepState};
use caster_contracts::state::ActionKind;
use caster_contracts::{CasterError, ErrorCode};
use caster_engine::scripted::{Call, Outcome, Script, ScriptStep, ScriptedAgents};
use caster_engine::{AgentPoll, AgentTask, Agents, NoAgents, mech, plan, store};
use caster_op::Ctx;
use caster_state::TickView;
use caster_state::engine as files;
use chrono::{TimeZone, Utc};
use common::*;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};

const S1: &str = "G1-S1";
const S2: &str = "G1-S2";

fn record(
    step: &str,
    kind: StepKind,
    slice: Option<&str>,
    why: &str,
    state: StepState,
    error: Option<&str>,
) -> StepRecord {
    let mut r = StepRecord::default();
    r.step = step.into();
    r.kind = kind;
    r.slice = slice.map(str::to_string);
    r.action = why.into();
    r.state = state;
    r.error = error.map(str::to_string);
    r
}

fn kinds_of(p: &caster_engine::Plan) -> Vec<(StepKind, Option<String>)> {
    p.starts.iter().map(|s| (s.kind, s.slice.clone())).collect()
}

#[test]
fn repeated_actions_run_again_after_done_steps() {
    let cfg = ProjectConfig::default();
    let why = "1 commit on main not on origin/main";
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Push, None, why)];
    let mut steps = Vec::new();
    // Three successive identical push actions, each done: all three run.
    for n in 1..=3u32 {
        let p = plan(&view, &steps, &cfg, true, 2, &[], None);
        assert_eq!(kinds_of(&p), [(StepKind::Push, None)], "push {n}");
        assert_eq!(p.starts[0].attempt, n);
        steps.push(record(
            &format!("p{n}"),
            StepKind::Push,
            None,
            why,
            StepState::Done,
            None,
        ));
    }
    // A failure, a success, a failure: not two in a row, so it runs again.
    for (n, state) in [(4, StepState::Failed), (5, StepState::Done), (6, StepState::Failed)] {
        steps.push(record(&format!("p{n}"), StepKind::Push, None, why, state, Some("e")));
    }
    assert_eq!(
        kinds_of(&plan(&view, &steps, &cfg, true, 2, &[], None)),
        [(StepKind::Push, None)]
    );

    // A launch: a worktree that worked is part of the attempt, so two failed builds in a row leave it.
    let mut launch = TickView::default();
    launch.actions = vec![action(ActionKind::Launch, Some("A"), "briefed")];
    let a = Some("A");
    let steps = [
        record("w1", StepKind::Worktree, a, "briefed", StepState::Done, None),
        record(
            "b1",
            StepKind::Build,
            a,
            "briefed",
            StepState::Failed,
            Some("the agent did not start: x"),
        ),
        record("w2", StepKind::Worktree, a, "briefed", StepState::Done, None),
        record(
            "b2",
            StepKind::Build,
            a,
            "briefed",
            StepState::Failed,
            Some("the agent did not start: y"),
        ),
    ];
    let p = plan(&launch, &steps, &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty());
    assert_eq!(
        p.reason,
        "left to the owner: launch A: failed twice (the agent did not start: y)"
    );
}

/// E6a: only the failures of steps that started at the engine run's start or later count, so starting the engine
/// again retries an action an earlier run left to the owner, and two failures in the new run leave it again.
#[test]
fn engine_failures_before_the_run_do_not_count() {
    let cfg = ProjectConfig::default();
    let why = "1 commit on main not on origin/main";
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Push, None, why)];
    let at = |h: u32| Utc.with_ymd_and_hms(2026, 11, 22, h, 0, 0).unwrap();
    let failed = |step: &str, h: u32| {
        let mut r = record(step, StepKind::Push, None, why, StepState::Failed, Some("e"));
        r.started_at = Some(at(h));
        r
    };
    let earlier = [failed("p1", 10), failed("p2", 11)];
    // With no run start, or in the run that saw them, the two failures leave the push to the owner.
    for run in [None, Some(at(9))] {
        let p = plan(&view, &earlier, &cfg, true, 2, &[], run);
        assert!(p.starts.is_empty(), "{run:?}: {:?}", kinds_of(&p));
        assert!(p.reason.contains("left to the owner: push"), "{}", p.reason);
    }
    // An engine started after them tries the push again.
    let p = plan(&view, &earlier, &cfg, true, 2, &[], Some(at(12)));
    assert_eq!(kinds_of(&p), [(StepKind::Push, None)]);
    // A failure with no start time is not known to be earlier, so it counts.
    let mut unknown = earlier.to_vec();
    for r in &mut unknown {
        r.started_at = None;
    }
    let p = plan(&view, &unknown, &cfg, true, 2, &[], Some(at(12)));
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    // One failure in the new run is not two in a row.
    let mut steps = earlier.to_vec();
    steps.push(failed("p3", 13));
    let p = plan(&view, &steps, &cfg, true, 2, &[], Some(at(12)));
    assert_eq!(kinds_of(&p), [(StepKind::Push, None)]);
    // Two are, and the reason names the new run's last error.
    let mut again = failed("p4", 14);
    again.error = Some("e4".into());
    steps.push(again);
    let p = plan(&view, &steps, &cfg, true, 2, &[], Some(at(12)));
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert!(p.reason.contains("failed twice (e4)"), "{}", p.reason);
}

/// A merge refused for what only an owner act lifts (`PROTECTED_PATH_TOUCHED`: the Allow; `REBASELINE_PENDING`: the
/// accept) is no failed try: `next` holds the merge until the act, after which it has its full tries (acceptance
/// pass 9: AUD0-S3, refused for protected paths as expected, then `RATCHET` once after the Allow, was left to the
/// owner at once). The same refusal right after it counts, so a merge `next` ranks while the refusal stands does
/// not loop.
#[test]
fn a_merge_refusal_that_waits_for_an_owner_act_is_no_failed_try() {
    let cfg = ProjectConfig::default();
    let why = "reviewed at 1111111, 0/0 decided";
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Merge, Some(S1), why)];
    let merge = |n: usize, error: &str| {
        record(
            &format!("m{n}"),
            StepKind::Merge,
            Some(S1),
            why,
            StepState::Failed,
            Some(error),
        )
    };
    let steps_of =
        |errors: &[&str]| -> Vec<StepRecord> { errors.iter().enumerate().map(|(n, e)| merge(n + 1, e)).collect() };
    let protected = "PROTECTED_PATH_TOUCHED: G1-S1 changes protected paths at 11111111: docs/guard.md; only the \
                     owner can allow it, for that commit (R-SPEC-01)";
    let pending = "REBASELINE_PENDING: G1-S1 rebaselines a.golden: the owner accepts its candidates first";
    // A weakening only the owner's loosening lifts: no fix of the lane's lifts it, so it counts as a failed try.
    let ratchet = "RATCHET: G1-S1 at 11111111 weakens a specialist's exam or what it is measured against: a.x: \
                   affected_by drops src/**. Only the owner can loosen an exam or a rubric, for that commit";
    let runs = |errors: &[&str], attempt: u32| {
        let p = plan(&view, &steps_of(errors), &cfg, true, 2, &[], None);
        assert_eq!(
            kinds_of(&p),
            [(StepKind::Merge, Some(S1.to_string()))],
            "{errors:?}: {}",
            p.reason
        );
        assert_eq!(p.starts[0].attempt, attempt, "{errors:?}");
    };
    let left = |errors: &[&str], last: &str| {
        let p = plan(&view, &steps_of(errors), &cfg, true, 2, &[], None);
        assert!(p.starts.is_empty(), "{errors:?}: {:?}", kinds_of(&p));
        assert_eq!(
            p.reason,
            format!("left to the owner: merge G1-S1: failed twice ({last})")
        );
    };
    // Refused for protected paths, then refused once after the Allow: one failed try, so the merge runs again.
    runs(&[protected, ratchet], 3);
    // A second failure after it is two in a row.
    left(&[protected, ratchet, ratchet], ratchet);
    // The owner's act gives the merge its full tries: a failure before the refusal does not add up with one after.
    runs(&["GATE_FAILED: the gate failed", protected, ratchet], 4);
    // The accept a rebaseline waits for, likewise; one of each kind in a row is two owner acts.
    runs(&[pending, ratchet], 3);
    runs(&[protected, pending, ratchet], 4);
    // The same refusal right after it counts (`next` ranked the merge while it stood): the merge does not loop.
    runs(&[protected, protected], 3);
    left(&[protected, protected, protected], protected);
    left(&[pending, pending, pending], pending);
    // Only the first of such a run is free: after it, one more failure is two in a row.
    left(&[protected, protected, ratchet], ratchet);
    // Only a merge's refusal is read so, and only by its code.
    left(
        &[ratchet, "the merge said PROTECTED_PATH_TOUCHED: no"],
        "the merge said PROTECTED_PATH_TOUCHED: no",
    );
}

/// A merge refused for what the slice's own lane can fix (`RATCHET` but a loosening's, `CHARTER_SCOPE`, the slice's
/// own `EXAM_INVALID`, `FOREIGN_HANDOFF`) goes back to the lane as a fix step instead of a failed try (acceptance
/// pass 13: SUM0-S3, refused `RATCHET` twice, ended the run); after the fix the merge runs again; the same refusal
/// after that fix is left to the owner, with no second round.
#[test]
fn a_merge_refusal_the_lane_can_fix_goes_back_to_the_lane_once() {
    let cfg = ProjectConfig::default();
    let why = "reviewed at 1111111, 0/0 decided";
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Merge, Some(S1), why)];
    let ratchet = "RATCHET: G1-S1 at 11111111 weakens a specialist's exam or what it is measured against, against \
                   the integration branch's head (R-PROOF-01): specialists/a/proof/exam.toml: a.x: threshold \
                   value_max's noise floor G1-S1@11111111 cites no proof.ran receipt. A noise floor no engine \
                   receipt measured is never loosened: drop that change from G1-S1";
    let charter = "CHARTER_SCOPE: G1-S1 changes a specialist's canon or exam, or an instrument, outside what a \
                   charter slice the owner opened may change: specialists/a/canon.md";
    let exam = "EXAM_INVALID: G1-S1 changes an exam that cannot be used (R-PROOF-02), read against caster.toml at \
                the integration branch's head: specialists/a/proof/exam.toml";
    let handoff = "FOREIGN_HANDOFF: G1-S1 changes a file another specialist produces for its consumers";
    let guarding = "EXAM_INVALID: an exam at the integration branch's head guards the work of G1-S1 and cannot be used";
    let protected = "PROTECTED_PATH_TOUCHED: G1-S1 changes protected paths at 22222222: specialists/a/proof/exam.toml";
    let merge = |n: usize, error: &str| {
        record(
            &format!("m{n}"),
            StepKind::Merge,
            Some(S1),
            why,
            StepState::Failed,
            Some(error),
        )
    };
    let fix = |n: usize, state: StepState| record(&format!("f{n}"), StepKind::Fix, Some(S1), why, state, None);
    let planned = |steps: &[StepRecord], since: Option<chrono::DateTime<Utc>>| {
        let p = plan(&view, steps, &cfg, true, 2, &[], since);
        (kinds_of(&p), p.reason)
    };
    let fix_step = vec![(StepKind::Fix, Some(S1.to_string()))];
    let merge_step = vec![(StepKind::Merge, Some(S1.to_string()))];
    // Each refusal the lane can fix: a fix step serving the merge's action, not a merge tried again.
    for refusal in [ratchet, charter, exam, handoff] {
        let (kinds, reason) = planned(&[merge(1, refusal)], None);
        assert_eq!(kinds, fix_step, "{refusal}: {reason}");
        // After the owner's Allow of an earlier protected refusal too.
        assert_eq!(
            planned(&[merge(1, protected), merge(2, refusal)], None).0,
            fix_step,
            "{refusal}"
        );
        // After the lane's fix, the merge runs again, and checks it again.
        let steps = [merge(1, refusal), fix(2, StepState::Done)];
        let p = plan(&view, &steps, &cfg, true, 2, &[], None);
        assert_eq!(kinds_of(&p), merge_step, "{refusal}");
        assert_eq!(p.starts[0].attempt, 2, "{refusal}");
        // The same refusal after the fix is the owner's: no second round, whatever counts the tries.
        let steps = [merge(1, refusal), fix(2, StepState::Done), merge(3, refusal)];
        for max in [2, 5] {
            let p = plan(&view, &steps, &cfg, true, max, &[], None);
            assert!(p.starts.is_empty(), "{refusal}: {:?}", kinds_of(&p));
            assert_eq!(
                p.reason,
                format!("left to the owner: merge G1-S1: refused again after the lane's fix ({refusal})")
            );
        }
        // So is it when the fix's new head needed the owner's Allow first.
        let steps = [
            merge(1, refusal),
            fix(2, StepState::Done),
            merge(3, protected),
            merge(4, refusal),
        ];
        assert!(
            planned(&steps, None).1.contains("refused again after the lane's fix"),
            "{refusal}"
        );
    }
    // Another refusal the lane can fix after the fix of the first one gets its own round.
    let steps = [merge(1, ratchet), fix(2, StepState::Done), merge(3, charter)];
    assert_eq!(planned(&steps, None).0, fix_step);
    // A conflict's fix is no round of a refusal: the refusal after it goes back to the lane.
    let conflict = "MERGE_CONFLICT: picking 1111111 for G1-S1: cherry-pick conflicts in a.txt";
    let steps = [merge(1, conflict), fix(2, StepState::Done), merge(3, ratchet)];
    assert_eq!(planned(&steps, None).0, fix_step);
    // Left to the owner for the action it refused: a lane moved on and judged again (a new `why`) merges once more.
    let steps = [merge(1, ratchet), fix(2, StepState::Done), merge(3, ratchet)];
    let mut moved = view.clone();
    moved.actions = vec![action(ActionKind::Merge, Some(S1), "reviewed at 3333333, 0/0 decided")];
    let p = plan(&moved, &steps, &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), merge_step, "{}", p.reason);
    // A fix step that fails is tried again, then left to the owner as any step; the merge is not tried meanwhile.
    assert_eq!(
        planned(&[merge(1, ratchet), fix(2, StepState::Failed)], None).0,
        fix_step
    );
    let (kinds, reason) = planned(
        &[merge(1, ratchet), fix(2, StepState::Failed), fix(3, StepState::Failed)],
        None,
    );
    assert!(kinds.is_empty(), "{kinds:?}");
    assert!(
        reason.starts_with("left to the owner: fix G1-S1: failed twice"),
        "{reason}"
    );
    // What no commit of the lane fixes is a failed try, as before: an exam at the integration head, or a weakening
    // only the owner's loosening lifts.
    let loosen = "RATCHET: G1-S1 at 11111111 weakens a.x: affected_by drops src/**. Only the owner can loosen an \
                  exam or a rubric, for that commit";
    for refusal in [guarding, loosen, "GATE_FAILED: the gate failed"] {
        assert_eq!(planned(&[merge(1, refusal)], None).0, merge_step, "{refusal}");
        let (kinds, reason) = planned(&[merge(1, refusal), merge(2, refusal)], None);
        assert!(kinds.is_empty(), "{refusal}: {kinds:?}");
        assert_eq!(
            reason,
            format!("left to the owner: merge G1-S1: failed twice ({refusal})")
        );
    }
    // A run started again (an owner's or a resume's engine start) gives the lane a new round: steps before it
    // count for nothing.
    let started = |mut r: StepRecord, minute: u32| {
        r.started_at =
            Some(Utc.with_ymd_and_hms(2026, 1, 1, 10, 0, 0).unwrap() + chrono::Duration::minutes(minute.into()));
        r
    };
    let before = [
        started(merge(1, ratchet), 1),
        started(fix(2, StepState::Done), 2),
        started(merge(3, ratchet), 3),
    ];
    let run = Some(Utc.with_ymd_and_hms(2026, 1, 1, 11, 0, 0).unwrap());
    assert!(planned(&before, None).1.contains("refused again"), "within one run");
    assert_eq!(planned(&before, run).0, merge_step, "the new run merges first");
    let mut after = before.to_vec();
    after.push(started(merge(4, ratchet), 61));
    assert_eq!(planned(&after, run).0, fix_step, "and sends a refusal back once more");
}

#[test]
fn an_action_that_failed_twice_is_left_to_the_owner() {
    let project = Project::new();
    project.plan_slice(S1, "Add the greeting");
    let ctx = project.ctx();
    let view = caster_state::tick_view(&ctx).unwrap();
    let push = view
        .actions
        .iter()
        .find(|a| a.kind == ActionKind::Push)
        .expect("a push is ranked")
        .why
        .clone();
    let ops = project.ops();
    for n in 1..=2 {
        let r = record(
            &format!("20260101-{n:04}-push"),
            StepKind::Push,
            None,
            &push,
            StepState::Failed,
            Some("PUSH_REMOTE: the origin refused"),
        );
        store::write_step(&ops, &r).unwrap();
    }
    let mut engine = project.engine(Box::new(NoAgents));
    let _guard = engine.open().unwrap();
    assert!(engine.tick().unwrap().is_empty(), "nothing more starts");
    let want = "left to the owner: push: failed twice (PUSH_REMOTE: the origin refused)";
    assert!(engine.state().1.contains(want), "{}", engine.state().1);
    assert!(files::read_state(&ops).unwrap().reason.contains(want));
    let status = project.op("engine.status", json!({}));
    assert!(status["reason"].as_str().unwrap().contains(want), "{status:#}");
    assert_eq!(files::read_steps(&ops).len(), 2);
    engine.shutdown("test over").unwrap();
}

#[test]
fn a_merge_the_owner_staged_is_never_finished_nor_aborted_by_the_engine() {
    let project = Project::new();
    reviewed_by_hand(&project, S1, "src/greeting.txt");
    project.op("merge.stage", json!({"id": S1}));
    let lock = caster_merge::merge::lock_path(&project.ops());
    let staged = std::fs::read_to_string(&lock).unwrap();

    let err = mech::merge(&caster::registry(), &project.ctx(), S1, "Add the greeting").unwrap_err();
    assert_eq!(err.code, ErrorCode::RunActive);
    assert_eq!(err.message, "a merge of G1-S1 is already staged; finish or abort it");
    assert_eq!(
        std::fs::read_to_string(&lock).unwrap(),
        staged,
        "the owner's stage is untouched"
    );

    // Through a tick, when `next` ranks the merge: the step fails the same way and the stage stays.
    let mut engine = project.engine(Box::new(NoAgents));
    let _guard = engine.open().unwrap();
    engine.tick().unwrap();
    if let Some(m) = files::read_steps(&project.ops())
        .into_iter()
        .find(|s| s.kind == StepKind::Merge)
    {
        assert_eq!(m.state, StepState::Failed);
        assert!(m.error.unwrap().contains("already staged"));
    }
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), staged);
    assert!(!project.kinds().iter().any(|k| k == "merged"));
    engine.shutdown("test over").unwrap();

    // The owner finishes it.
    project.op("merge.finish", json!({"id": S1}));
    assert!(!lock.exists());
}

/// Points `[engine] worktrees` at `value` in the working tree's `caster.toml` (uncommitted: only the context reads
/// it here).
fn set_worktrees(project: &Project, value: &str) {
    let path = project.root().join("caster.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let base = text.split("\n[engine]\n").next().unwrap().trim_end().to_string();
    std::fs::write(&path, format!("{base}\n\n[engine]\nworktrees = \"{value}\"\n")).unwrap();
}

#[test]
fn cleanup_refuses_hostile_ids_and_dirs_that_are_not_its_lanes() {
    let project = Project::new();
    let ctx = project.ctx();
    for id in ["", " ", ".", "..", "../x", "a/b", "a\\b", "C:x", "/abs"] {
        let err = mech::cleanup(&ctx, id).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage, "{id:?}: {}", err.message);
    }

    // `[engine] worktrees = "."`: a dir of the main checkout named like a slice is not a lane, so it stays.
    let text = std::fs::read_to_string(project.root().join("caster.toml")).unwrap();
    assert!(!text.contains("[engine]"), "the fixture's config has no [engine] yet");
    set_worktrees(&project, ".");
    std::fs::create_dir_all(project.root().join("docs")).unwrap();
    std::fs::write(project.root().join("docs/keep.md"), "keep\n").unwrap();
    let ctx = project.ctx();
    let err = mech::cleanup(&ctx, "docs").unwrap_err();
    assert_eq!(err.code, ErrorCode::GitFailed, "{}", err.message);
    assert!(err.message.contains("so it stays"), "{}", err.message);
    assert!(project.root().join("docs/keep.md").is_file());

    // `[engine] worktrees = ".."`: the lane dir of a slice named like the checkout's dir is the checkout itself.
    set_worktrees(&project, "..");
    let ctx = project.ctx();
    let name = project.root().file_name().unwrap().to_string_lossy().into_owned();
    let err = mech::cleanup(&ctx, &name).unwrap_err();
    assert_eq!(err.code, ErrorCode::ConfigInvalid, "{}", err.message);
    assert!(project.root().join("README.md").is_file());
}

#[test]
fn cleanup_removes_the_lane_its_branch_and_its_scratch_dir() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let ctx = project.ctx();
    let dir = mech::worktree(&caster::registry(), &ctx, S1).unwrap().dir;
    std::fs::write(dir.join("untracked.txt"), "left behind\n").unwrap();
    let scratch_rel = ctx.project().unwrap().config.paths.scratch.replace("{id}", S1);
    assert!(scratch_rel.contains(S1), "{scratch_rel}");
    let scratch = project.root().join(&scratch_rel);
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("out.log"), "x\n").unwrap();

    let line = mech::cleanup(&ctx, S1).unwrap();
    assert!(!dir.exists(), "{line}");
    assert!(!mech::branch_exists(&ctx, project.root(), S1));
    assert!(!scratch.exists());
    assert!(line.contains(&scratch_rel) && line.contains("lane/G1-S1"), "{line}");
    assert_eq!(mech::cleanup(&ctx, S1).unwrap(), "nothing left to remove");
}

/// Merges a reviewed slice the way someone other than the engine would, and records that the engine launched it.
fn merged_by_hand(project: &Project, id: &str, file: &str) {
    reviewed_by_hand(project, id, file);
    mech::merge(&caster::registry(), &project.ctx(), id, &format!("Add {file}")).unwrap();
    let mut wt = record(
        &format!("20260101-00{}-worktree-{id}", &id[id.len() - 1..]),
        StepKind::Worktree,
        Some(id),
        "briefed",
        StepState::Done,
        None,
    );
    wt.attempt = 1;
    store::write_step(&project.ops(), &wt).unwrap();
}

#[test]
fn merged_lanes_are_cleaned_up_and_a_failing_cleanup_is_left_to_the_owner() {
    let project = Project::new();
    merged_by_hand(&project, S1, "src/a.txt");
    merged_by_hand(&project, S2, "src/b.txt");
    let ctx = project.ctx();
    let p = ctx.project().unwrap().clone();
    let lane1 = mech::lane_dir(&p, S1);
    let lane2 = mech::lane_dir(&p, S2);
    assert!(lane1.is_dir() && lane2.is_dir());
    // G1-S2's lane dir is no checkout any more: its cleanup cannot remove it.
    project.git(&["worktree", "remove", "--force", &fwd(&lane2)]);
    std::fs::create_dir_all(&lane2).unwrap();
    std::fs::write(lane2.join("notes.txt"), "mine\n").unwrap();

    let mut engine = project.engine(Box::new(NoAgents));
    let _guard = engine.open().unwrap();
    let cleanups = |state: StepState, id: &str| {
        files::read_steps(&project.ops())
            .into_iter()
            .filter(|s| s.kind == StepKind::Cleanup && s.slice.as_deref() == Some(id) && s.state == state)
            .count()
    };
    for _ in 0..4 {
        engine.tick().unwrap();
    }
    assert_eq!(cleanups(StepState::Done, S1), 1);
    assert!(!lane1.exists() && !mech::branch_exists(&ctx, project.root(), S1));
    assert_eq!(cleanups(StepState::Failed, S2), 2, "tried twice, then left");
    assert!(
        lane2.join("notes.txt").is_file(),
        "a dir that is not a lane checkout stays"
    );
    let reason = engine.state().1.to_string();
    assert!(
        reason.contains("left to the owner: cleanup G1-S2: failed twice (GIT_FAILED: cannot remove"),
        "{reason}"
    );
    engine.tick().unwrap();
    assert_eq!(cleanups(StepState::Failed, S2), 2, "no third try");
    engine.shutdown("test over").unwrap();
}

/// An `Agents` that records what the step's file said when `start` was called, then refuses to start.
struct Probe {
    ops: std::path::PathBuf,
    seen: Arc<Mutex<Vec<Option<StepRecord>>>>,
}

impl Agents for Probe {
    fn start(&mut self, _ctx: &Ctx, task: &AgentTask) -> Result<StepAgent, CasterError> {
        self.seen.lock().unwrap().push(files::read_step(&self.ops, &task.step));
        Err(CasterError::new(ErrorCode::ProviderUnavailable, "probe"))
    }
    fn poll(&mut self, _ctx: &Ctx, _step: &mut StepRecord) -> AgentPoll {
        AgentPoll::Running
    }
    fn cancel(&mut self, _step: &mut StepRecord) {}
    fn resume(&mut self, _ctx: &Ctx, _step: &StepRecord) -> Result<StepAgent, CasterError> {
        Err(CasterError::new(ErrorCode::ProviderUnavailable, "probe"))
    }
}

#[test]
fn an_agent_step_is_written_before_its_agent_starts_and_started_again_if_lost() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let ops = project.ops();

    // The record is on disk, running with no agent, when `Agents::start` is called.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let probe = Probe {
        ops: ops.clone(),
        seen: Arc::clone(&seen),
    };
    let mut engine = project.engine(Box::new(probe));
    let guard = engine.open().unwrap();
    engine.tick().unwrap();
    let first = seen
        .lock()
        .unwrap()
        .first()
        .cloned()
        .flatten()
        .expect("the record was written first");
    assert_eq!((first.kind, first.state), (StepKind::Build, StepState::Running));
    assert!(first.agent.is_none());
    let failed = files::read_step(&ops, &first.step).unwrap();
    assert_eq!(failed.state, StepState::Failed);
    engine.shutdown("test over").unwrap();
    drop(guard);
    drop(engine);

    // An engine that ended between the record and the start: recovery starts the step again, same step, no
    // recovery counted; a review whose lane is gone fails instead of running in the main checkout.
    let ctx = project.ctx();
    let dir = mech::lane_dir(ctx.project().unwrap(), S1);
    assert!(dir.is_dir(), "the launch made the worktree");
    let mut lost = record(
        "20260101-0101-build-G1-S1",
        StepKind::Build,
        Some(S1),
        "briefed",
        StepState::Running,
        None,
    );
    lost.attempt = 1;
    let orphan = record(
        "20260101-0102-review-G1-S2",
        StepKind::Review,
        Some(S2),
        "built",
        StepState::Running,
        None,
    );
    store::write_step(&ops, &lost).unwrap();
    store::write_step(&ops, &orphan).unwrap();
    let agents = ScriptedAgents::new(Script {
        steps: vec![ScriptStep {
            kind: StepKind::Build,
            slice: Some(S1.into()),
            outcome: Outcome::Hang,
            ..ScriptStep::default()
        }],
        ..Script::default()
    });
    let calls = agents.calls();
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        [Call::Start {
            step: lost.step.clone(),
            kind: StepKind::Build,
            slice: Some(S1.into())
        }]
    );
    let again = files::read_step(&ops, &lost.step).unwrap();
    assert_eq!(
        (again.state, again.recoveries, again.attempt),
        (StepState::Running, 0, 1)
    );
    assert_eq!(again.agent.unwrap().cwd, fwd(&dir));
    let orphan = files::read_step(&ops, &orphan.step).unwrap();
    assert_eq!(orphan.state, StepState::Failed);
    assert!(orphan.error.unwrap().contains("no worktree for lane G1-S2"));
    engine.shutdown("test over").unwrap();
}

#[test]
fn caster_status_lists_the_engines_running_steps() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let agents = ScriptedAgents::new(Script {
        steps: vec![ScriptStep {
            kind: StepKind::Build,
            outcome: Outcome::Hang,
            ..ScriptStep::default()
        }],
        ..Script::default()
    });
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();
    engine.tick().unwrap();

    let out = caster::registry()
        .run_json(&project.ctx(), "status", json!({"card": true}))
        .unwrap();
    let running = &out.json["engine"]["running"];
    assert_eq!(running[0]["kind"], "build", "{:#}", out.json);
    assert_eq!(running[0]["slice"], S1);
    assert_eq!(out.json["engine"]["state"], "running");
    assert!(out.text.contains("Engine: running"), "{}", out.text);
    assert!(out.text.contains("running build G1-S1 (0 min)"), "{}", out.text);
    engine.shutdown("test over").unwrap();
}

#[test]
fn step_ids_count_per_day() {
    let tmp = tempfile::tempdir().unwrap();
    let ops = tmp.path();
    let day1 = Utc.with_ymd_and_hms(2026, 1, 1, 10, 0, 0).unwrap();
    let day2 = Utc.with_ymd_and_hms(2026, 1, 2, 10, 0, 0).unwrap();
    let mut r = record("20260101-0007-push", StepKind::Push, None, "", StepState::Done, None);
    store::write_step(ops, &r).unwrap();
    assert_eq!(
        store::next_step_id(ops, day1, StepKind::Push, None),
        "20260101-0008-push"
    );
    assert_eq!(
        store::next_step_id(ops, day2, StepKind::Merge, Some(S1)),
        "20260102-0001-merge-G1-S1"
    );
    r.step = "20260102-0001-merge-G1-S1".into();
    store::write_step(ops, &r).unwrap();
    assert_eq!(
        store::next_step_id(ops, day2, StepKind::Push, None),
        "20260102-0002-push"
    );
    assert!(Path::new(ops).join("engine").is_dir());
}
