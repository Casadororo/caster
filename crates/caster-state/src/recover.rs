//! Recovery after a cut, a dead run or a stale lane (architecture §13, §12.3): one action per cut item.
//!
//! - An Agent lane whose agent is still alive: SendMessage to the recorded agent (the SendMessage guard allows it,
//!   because the lane is recorded with `kind = "agent"`).
//! - An Agent lane whose session is lost: `relaunch`, with the lane plan of the surviving worktree.
//! - A Workflow lane: the Workflow tool with `resumeFromRunId` when the run is recorded; otherwise the tool alone, with
//!   a `why` that says to look the run up (never a guessed run ID, never a message to a workflow agent).
//! - An executor run: `executor fetch` when its branch has commits, else a fresh `caster run`.

use crate::evidence::RunEvidence;
use crate::paths::git_env;
use crate::{Evidence, SliceState};
use caster_contracts::ledger::Event;
use caster_contracts::state::{ActionDo, ActionKind, Flag, NextAction, RecoverOutput, RunKind, Stage};
use caster_io::gitx::Git;
use caster_op::{Ctx, ProjectHandle};
use serde_json::json;
use std::path::PathBuf;

/// The message that resumes a live Agent lane.
pub(crate) fn resume_message(id: &str) -> String {
    format!("Resume {id}: run git status && git log -3 in your worktree, continue from the brief, same final report.")
}

fn action(kind: ActionKind, id: &str, why: String, d: ActionDo) -> NextAction {
    let mut a = NextAction::default();
    a.kind = kind;
    a.id = Some(id.to_string());
    a.why = why;
    a.do_ = d;
    a
}

/// Whether the lane's agent is alive: a subagent with that ID that has not finished, been cut or gone silent.
fn agent_alive(e: &Evidence, agent: &str) -> bool {
    !agent.is_empty()
        && e.subagents
            .iter()
            .any(|s| s.agent_id == agent && matches!(s.status.as_str(), "working" | "running" | "waiting"))
}

/// Whether the lane is recorded as an Agent lane in `lanes.json` (the SendMessage guard's condition).
fn recorded_agent_lane(e: &Evidence, id: &str, agent: &str) -> bool {
    e.lanes.iter().any(|l| {
        l.kind == caster_contracts::config::LaneKind::Agent
            && (l.agent_id.as_deref() == Some(agent) || l.id.as_deref() == Some(id))
    })
}

/// The surviving worktree of a lane: the one the ledger recorded, else the worktree on its branch.
fn worktree_of(e: &Evidence, s: &SliceState) -> Option<String> {
    if let Some(w) = s.facts.worktree.as_deref().filter(|w| PathBuf::from(w).is_dir()) {
        return Some(w.to_string());
    }
    let branch = s.facts.lane_branch.as_deref()?;
    e.worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some(branch) && w.path.is_dir())
        .map(|w| w.path.to_string_lossy().into_owned())
}

/// The recorded workflow run of a Workflow lane, if any. Nothing is guessed: the lane branch name is not a run ID,
/// and a wrong ID in a ready `do` payload resumes the wrong run or fails.
///
/// CR: caster-contracts::state::LaneInfo.run_id — the workflow run ID is not recorded yet; until it is, the session
/// recorded for the lane in `lanes.json` stands in for it.
fn workflow_run(e: &Evidence, s: &SliceState) -> Option<String> {
    e.lanes
        .iter()
        .find(|l| l.id.as_deref() == Some(s.id.raw.as_str()))
        .and_then(|l| l.session_id.as_deref())
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
}

/// The action that brings one cut lane back.
pub(crate) fn lane_action(e: &Evidence, s: &SliceState) -> NextAction {
    let id = s.id.raw.as_str();
    let agent = s.facts.agent_id.clone().unwrap_or_default();
    if s.facts.lane_kind == Some(RunKind::Workflow) {
        let mut d = ActionDo::default();
        d.tool = Some("Workflow".into());
        let why = match workflow_run(e, s) {
            Some(run) => {
                d.args = Some(json!({"resumeFromRunId": run}));
                "workflow lane cut; its agents restart".to_string()
            }
            None => {
                let branch = s.facts.lane_branch.as_deref().unwrap_or("unknown");
                format!(
                    "workflow lane cut; run ID unknown (branch {branch}): look up the runId in the Workflow tool \
                     result, then resume with resumeFromRunId; its agents restart"
                )
            }
        };
        return action(ActionKind::Resume, id, why, d);
    }
    if agent_alive(e, &agent) && recorded_agent_lane(e, id, &agent) {
        let mut d = ActionDo::default();
        d.tool = Some("SendMessage".into());
        d.args = Some(json!({"to": agent, "message": resume_message(id)}));
        return action(ActionKind::Resume, id, format!("lane cut; agent {agent} is alive"), d);
    }
    let mut d = ActionDo::default();
    d.agent = Some("caster:lane".into());
    d.tool = Some("lane_plan".into());
    let why = match worktree_of(e, s) {
        Some(w) => {
            d.args = Some(json!({"id": id, "resume": w}));
            format!("lane cut; session lost; worktree {w} survives")
        }
        None => {
            d.args = Some(json!({"id": id}));
            "lane cut; session lost; no worktree survives".to_string()
        }
    };
    action(ActionKind::Relaunch, id, why, d)
}

/// The action for a dead executor run: fetch when the executor's branch has `commits`, else run again.
pub(crate) fn run_action(run: &RunEvidence, commits: usize) -> NextAction {
    let mut d = ActionDo::default();
    if commits > 0 {
        d.cmd = Some(format!("caster executor fetch {} {}", run.executor, run.id));
        action(
            ActionKind::CheckRun,
            &run.id,
            format!("{} run died; its branch has {commits} commit(s)", run.executor),
            d,
        )
    } else {
        d.cmd = Some(format!("caster run {} --executor {}", run.id, run.executor));
        d.background = Some(true);
        action(
            ActionKind::CheckRun,
            &run.id,
            format!("{} run died with no commits", run.executor),
            d,
        )
    }
}

/// The commits on `<executor>/<ID>` in the executor's clone (machine config `[[executors]] clone`) that the
/// integration branch lacks; 0 when the clone is not configured on this machine or cannot be read.
pub(crate) fn clone_commits(ctx: &Ctx, p: &ProjectHandle, run: &RunEvidence) -> usize {
    let home = ctx.env.home();
    let Some(clone) = ctx
        .user
        .executors
        .iter()
        .filter(|x| x.name == run.executor && (x.project.is_empty() || x.project == p.id))
        .find_map(|x| caster_op::expand_home(x.clone.trim(), home.as_deref()))
    else {
        return 0;
    };
    let Ok(git) = Git::open_with(&clone, git_env(&ctx.env)) else {
        return 0;
    };
    let branch = format!("refs/heads/{}/{}", run.executor, run.id);
    if !git.refs(&branch).is_ok_and(|r| r.iter().any(|x| x.name == branch)) {
        return 0;
    }
    let base = format!("refs/remotes/origin/{}", p.config.git.integration_branch);
    let range = if git.refs(&base).is_ok_and(|r| r.iter().any(|x| x.name == base)) {
        format!("{base}..{branch}")
    } else {
        branch
    };
    git.log(&range, None, None).map(|c| c.len()).unwrap_or(0)
}

/// `recover`: one action per cut lane, dead run, and lane recorded as cut.
pub(crate) fn recover(ctx: &Ctx, e: &Evidence, slices: &[SliceState]) -> RecoverOutput {
    let mut out = RecoverOutput::default();
    out.cut_at = e
        .ledger
        .iter()
        .rev()
        .find_map(|l| matches!(l.event, Event::Cut(_)).then_some(l.ts));
    let Ok(p) = ctx.project() else {
        return out;
    };
    let mut done: Vec<String> = Vec::new();
    for s in slices {
        let recorded_cut = e
            .lanes
            .iter()
            .any(|l| l.id.as_deref() == Some(s.id.raw.as_str()) && l.state == "cut");
        // V15: a cut that StopFailure did not record for a subagent; a lane still building with no report whose
        // agent is no longer alive, after a recorded cut.
        let silent_after_cut = out.cut_at.is_some_and(|cut| {
            s.row.stage == Stage::Building
                && !s.facts.run_active
                && s.facts.lane_kind != Some(RunKind::Executor)
                && s.facts.reported_at.is_none_or(|r| r < cut)
                && s.facts.started_at.is_some_and(|t| t <= cut)
                && !agent_alive(e, s.facts.agent_id.as_deref().unwrap_or(""))
        });
        if s.row.flags.contains(&Flag::Cut) || recorded_cut || silent_after_cut {
            out.actions.push(lane_action(e, s));
            done.push(s.id.raw.clone());
        }
    }
    for run in e.runs.iter().filter(|r| r.dead() && !done.contains(&r.id)) {
        out.actions.push(run_action(run, clone_commits(ctx, p, run)));
    }
    for (n, a) in out.actions.iter_mut().enumerate() {
        a.rank = u32::try_from(n + 1).unwrap_or(u32::MAX);
    }
    out
}
