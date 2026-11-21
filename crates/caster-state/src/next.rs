//! `next`: the deterministic ranking of architecture §13, each action with a ready `do` payload (§6.4).
//!
//! The order: push owed, merges ready, findings to decide, reviews to run (re-reviews of stale reviews too), cut
//! lanes to resume or relaunch, stalled lanes and stalled or dead executor runs, launches (executor-routed first
//! when the verdict is not `go`; none during a hold, at `max_parallel`, or when `touches` overlap a running lane),
//! briefs to write, and owner questions, which are shown and never acted on: first the ones an engine step waits on
//! (engine §7), each naming the step. A launch or a brief needs every dependency merged; the slices that wait are
//! listed apart ([`waiting`]).

use crate::derive::sha7;
use crate::recover;
use crate::{Evidence, SliceState};
use caster_contracts::economy::Verdict;
use caster_contracts::engine::StepRecord;
use caster_contracts::owner::Question;
use caster_contracts::state::{ActionDo, ActionKind, Flag, NextAction, RunKind, Stage};
use caster_op::{Ctx, ProjectHandle};
use chrono::{DateTime, Utc};
use serde_json::json;
use std::collections::BTreeSet;

/// What the ranking reads besides the derived slices.
pub(crate) struct Inputs<'a> {
    pub ctx: &'a Ctx,
    pub project: &'a ProjectHandle,
    pub evidence: &'a Evidence,
    pub slices: &'a [SliceState],
    pub questions: &'a [Question],
    /// The engine's steps that wait on the owner's answers (engine §7).
    pub waiting: &'a [StepRecord],
    pub verdict: Verdict,
    pub now: DateTime<Utc>,
}

/// One action before ranking.
fn action(kind: ActionKind, id: Option<&str>, why: String, d: ActionDo) -> NextAction {
    let mut a = NextAction::default();
    a.kind = kind;
    a.id = id.map(str::to_string);
    a.why = why;
    a.do_ = d;
    a
}

fn cmd(c: String) -> ActionDo {
    let mut d = ActionDo::default();
    d.cmd = Some(c);
    d
}

fn agent_prompt(agent: &str, prompt: String) -> ActionDo {
    let mut d = ActionDo::default();
    d.agent = Some(agent.to_string());
    d.prompt = Some(prompt);
    d
}

/// A tool call whose result carries the prompt for `agent` (the lane plan or the review packet).
fn agent_via_tool(agent: Option<&str>, tool: &str, args: serde_json::Value) -> ActionDo {
    let mut d = ActionDo::default();
    d.agent = agent.map(str::to_string);
    d.tool = Some(tool.to_string());
    d.args = Some(args);
    d
}

/// The `do` of a merge (architecture §6.4).
pub(crate) fn merge_prompt(id: &str) -> String {
    format!("Merge {id}: caster merge stage {id}, apply FIX items, caster merge finish {id}.")
}

/// Every action, ranked from 1.
pub(crate) fn rank(i: &Inputs) -> Vec<NextAction> {
    let e = i.evidence;
    let cfg = &i.project.config;
    let mut out: Vec<NextAction> = Vec::new();

    // 1. Push owed.
    if e.integration.ahead > 0 {
        let n = e.integration.ahead;
        let word = if n == 1 { "commit" } else { "commits" };
        out.push(action(
            ActionKind::Push,
            None,
            format!(
                "{n} {word} on {} not on {}/{}",
                e.integration.branch, cfg.git.remote, e.integration.branch
            ),
            cmd("caster push".into()),
        ));
    }

    // 2. Merges ready: reviewed, review not stale, every finding decided.
    for s in i.slices.iter().filter(|s| merge_ready(s)) {
        let f = s.facts.findings;
        out.push(action(
            ActionKind::Merge,
            Some(&s.id.raw),
            format!(
                "reviewed at {}, {f}/{f} decided",
                sha7(s.facts.review_sha.as_deref().unwrap_or(""))
            ),
            agent_prompt("caster:merger", merge_prompt(&s.id.raw)),
        ));
    }

    // 3. Findings to decide.
    for s in i
        .slices
        .iter()
        .filter(|s| s.row.stage == Stage::Reviewed && s.row.flags.contains(&Flag::Undecided))
    {
        out.push(action(
            ActionKind::Decide,
            Some(&s.id.raw),
            format!("{} of {} findings undecided", s.facts.undecided.len(), s.facts.findings),
            agent_via_tool(None, "review_digest", json!({"id": s.id.raw})),
        ));
    }

    // 4. Reviews to run, re-reviews of stale reviews included.
    for s in i.slices.iter().filter(|s| review_due(s)) {
        let head = sha7(s.facts.lane_head.as_deref().unwrap_or(""));
        let why = if s.row.flags.contains(&Flag::StaleReview) {
            format!(
                "lane moved to {head} after the review at {}",
                sha7(s.facts.review_sha.as_deref().unwrap_or(""))
            )
        } else {
            format!("built at {head}, not reviewed")
        };
        out.push(action(
            ActionKind::Review,
            Some(&s.id.raw),
            why,
            agent_via_tool(Some("caster:reviewer"), "review_packet", json!({"id": s.id.raw})),
        ));
    }

    // 5. Cut lanes to resume or relaunch.
    for s in i.slices.iter().filter(|s| s.row.flags.contains(&Flag::Cut)) {
        out.push(recover::lane_action(e, s));
    }

    // 6. Stalled lanes, silent or dead executor runs.
    let stall_min = i64::from(cfg.lane.stall_min);
    for s in i.slices.iter() {
        if s.row.flags.contains(&Flag::Stalled) && !s.row.flags.contains(&Flag::Cut) {
            let idle = s
                .facts
                .agent_id
                .as_ref()
                .and_then(|a| e.idle.get(a))
                .map(|m| format!("transcript idle {m:.0} min"))
                .unwrap_or_else(|| "the lane recorded a stall".to_string());
            out.push(action(
                ActionKind::CheckStalled,
                Some(&s.id.raw),
                idle,
                cmd(format!("caster slice explain {}", s.id.raw)),
            ));
        }
    }
    for run in &e.runs {
        if run.dead() {
            out.push(recover::run_action(run, recover::clone_commits(i.ctx, i.project, run)));
        } else if run.active()
            && let Some(at) = run.stream_at.or(run.lock.as_ref().map(|l| l.started_at))
            && (i.now - at).num_minutes() > stall_min
        {
            out.push(action(
                ActionKind::CheckRun,
                Some(&run.id),
                format!("{} run silent for {} min", run.executor, (i.now - at).num_minutes()),
                cmd(format!("caster slice explain {}", run.id)),
            ));
        }
    }

    // 7. Launches.
    out.extend(launches(i));

    // 8. Briefs to write.
    let hold = caster_core::owner::hold_state(&e.ledger);
    let blocks = |role: &str| hold.active && cfg.owner.hold_blocks.iter().any(|b| b.trim() == role);
    if !blocks("brief-writer") {
        for s in i
            .slices
            .iter()
            .filter(|s| s.row.stage == Stage::Planned && unmet_depends(s, i.slices).is_empty())
        {
            out.push(action(
                ActionKind::Brief,
                Some(&s.id.raw),
                if s.row.title.is_empty() {
                    "planned, no brief".to_string()
                } else {
                    format!("planned: {}", s.row.title)
                },
                agent_prompt("caster:brief-writer", format!("Brief {}.", s.id.raw)),
            ));
        }
    }

    // 9. Owner questions and gates waiting: shown, never acted on. The questions an engine step waits on come first,
    //    each naming the step (engine §7).
    let waits_on = |q: &Question| {
        let tag = format!("Q{}", q.n);
        i.waiting.iter().find(|s| s.questions.iter().any(|x| x.trim() == tag))
    };
    let mut open: Vec<&Question> = i.questions.iter().filter(|q| q.is_open()).collect();
    open.sort_by_key(|q| waits_on(q).is_none());
    for q in open {
        let mut why = format!("question {} open: {}", q.n, q.title);
        if let Some(d) = q.default.as_deref().filter(|d| !d.is_empty()) {
            why.push_str(&format!(" (default {d})"));
        }
        if let Some(s) = waits_on(q) {
            let what = match s.slice.as_deref().filter(|x| !x.is_empty()) {
                Some(id) => format!("{} {id}", s.kind.as_str()),
                None => s.kind.as_str().to_string(),
            };
            why.push_str(&format!("; the {what} step {} waits on it", s.step));
        }
        out.push(action(
            ActionKind::AskOwner,
            q.blocks.first().map(String::as_str),
            why,
            agent_via_tool(None, "questions", json!({"open": true})),
        ));
    }
    for gname in gates_waiting(i.project, e, i.slices) {
        out.push(action(
            ActionKind::AskOwner,
            None,
            format!("owner gate {gname} waits for sign-off"),
            agent_via_tool(None, "owner_state", json!({})),
        ));
    }

    for (n, a) in out.iter_mut().enumerate() {
        a.rank = u32::try_from(n + 1).unwrap_or(u32::MAX);
    }
    out
}

/// Reviewed at the lane head, every finding decided, and not rejected.
pub(crate) fn merge_ready(s: &SliceState) -> bool {
    s.row.stage == Stage::Reviewed
        && !s.row.flags.contains(&Flag::StaleReview)
        && !s.row.flags.contains(&Flag::Undecided)
        && !s.row.flags.contains(&Flag::Rejected)
}

/// Built and not reviewed, or reviewed at a commit the lane has moved past; never a rejected slice.
pub(crate) fn review_due(s: &SliceState) -> bool {
    !s.row.flags.contains(&Flag::Rejected)
        && !s.row.flags.contains(&Flag::Cut)
        && (s.row.stage == Stage::Built || (s.row.stage == Stage::Reviewed && s.row.flags.contains(&Flag::StaleReview)))
}

/// The owner gates whose covered slices are all merged, with at least one, and not yet signed off.
pub(crate) fn gates_waiting(p: &ProjectHandle, e: &Evidence, slices: &[SliceState]) -> Vec<String> {
    let g = caster_core::ids::IdGrammar::from_cfg(&p.config.ids).unwrap_or_default();
    p.config
        .owner_gates
        .iter()
        .filter(|gate| !caster_core::owner::signed_off(&e.ledger, &gate.name))
        .filter(|gate| {
            let covered: Vec<&SliceState> = slices
                .iter()
                .filter(|s| gate.covers.iter().any(|c| g.glob_match(c.trim(), &s.id)))
                .collect();
            !covered.is_empty() && covered.iter().all(|s| s.row.stage >= Stage::Merged)
        })
        .map(|gate| gate.name.clone())
        .collect()
}

/// The slices that wait on a dependency: planned or briefed, not rejected, with a dependency that has not merged.
/// `next` proposes no brief or launch for them; it lists them, with what they wait on, after its ranked actions.
pub(crate) fn waiting(slices: &[SliceState]) -> Vec<(&SliceState, Vec<&str>)> {
    slices
        .iter()
        .filter(|s| matches!(s.row.stage, Stage::Planned | Stage::Briefed) && !s.row.flags.contains(&Flag::Rejected))
        .map(|s| (s, unmet_depends(s, slices)))
        .filter(|(_, on)| !on.is_empty())
        .collect()
}

/// The slices a planned slice depends on that have not merged.
pub(crate) fn unmet_depends<'a>(s: &'a SliceState, slices: &[SliceState]) -> Vec<&'a str> {
    let Some(p) = &s.facts.planned else {
        return Vec::new();
    };
    p.depends
        .iter()
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .filter(|d| !slices.iter().any(|x| x.id.raw == *d && x.row.stage >= Stage::Merged))
        .collect()
}

/// The executor a slice is routed to: the plan's `executor`, when it is not the primary and the project enables it.
pub(crate) fn routed_executor(p: &ProjectHandle, s: &SliceState) -> Option<String> {
    let name = s.facts.planned.as_ref()?.executor.trim().to_string();
    if name.is_empty() || name == caster_core::conventions::PRIMARY_EXECUTOR {
        return None;
    }
    p.config.executors.get(&name).filter(|x| x.enabled).map(|_| name)
}

/// Whether a slice occupies a lane: building on an Agent or Workflow lane (not an executor run).
fn on_claude_lane(s: &SliceState) -> bool {
    s.row.stage == Stage::Building && !s.facts.run_active && s.facts.lane_kind != Some(RunKind::Executor)
}

/// The launches: briefed slices that have not started, with their dependencies merged.
fn launches(i: &Inputs) -> Vec<NextAction> {
    let e = i.evidence;
    let cfg = &i.project.config;
    let hold = caster_core::owner::hold_state(&e.ledger);
    let blocks = |role: &str| hold.active && cfg.owner.hold_blocks.iter().any(|b| b.trim() == role);
    let running: Vec<&SliceState> = i.slices.iter().filter(|s| on_claude_lane(s)).collect();
    let pending: BTreeSet<String> = e
        .lanes
        .iter()
        .filter(|l| l.state == "pending" || l.state == "running")
        .filter_map(|l| l.id.clone())
        .collect();
    let mut claude_busy = running.len()
        + pending
            .iter()
            .filter(|id| !running.iter().any(|s| s.id.raw == **id))
            .count();
    let max = usize::try_from(cfg.lane.max_parallel.max(1)).unwrap_or(usize::MAX);
    let mut busy_touches: Vec<String> = running.iter().flat_map(|s| touches(i.project, s)).collect();
    let busy_executors: BTreeSet<String> = e
        .runs
        .iter()
        .filter(|r| r.active())
        .map(|r| r.executor.clone())
        .collect();

    let mut exec_out: Vec<NextAction> = Vec::new();
    let mut claude_out: Vec<NextAction> = Vec::new();
    let mut taken_exec: BTreeSet<String> = BTreeSet::new();
    for s in i.slices.iter().filter(|s| {
        s.row.stage == Stage::Briefed
            && !s.row.flags.contains(&Flag::Rejected)
            // A dead run has its own action (fetch or re-run); a second launch would duplicate it.
            && !s.row.flags.contains(&Flag::RunDead)
            && !pending.contains(&s.id.raw)
            && unmet_depends(s, i.slices).is_empty()
    }) {
        let t = touches(i.project, s);
        if overlaps(&t, &busy_touches) {
            continue;
        }
        match routed_executor(i.project, s) {
            Some(exec) => {
                if blocks("executor") || busy_executors.contains(&exec) || taken_exec.contains(&exec) {
                    continue;
                }
                taken_exec.insert(exec.clone());
                let mut d = cmd(format!("caster run {} --executor {exec}", s.id.raw));
                d.background = Some(true);
                exec_out.push(action(
                    ActionKind::LaunchExecutor,
                    Some(&s.id.raw),
                    format!("briefed, routed to {exec}"),
                    d,
                ));
                busy_touches.extend(t);
            }
            None => {
                if blocks("lane") || i.verdict == Verdict::Hold || claude_busy >= max {
                    continue;
                }
                claude_busy += 1;
                let why = if i.verdict == Verdict::Slow {
                    "briefed, dependencies merged; budget slow".to_string()
                } else {
                    "briefed, dependencies merged".to_string()
                };
                claude_out.push(action(
                    ActionKind::Launch,
                    Some(&s.id.raw),
                    why,
                    agent_via_tool(Some("caster:lane"), "lane_plan", json!({"id": s.id.raw})),
                ));
                busy_touches.extend(t);
            }
        }
    }
    let mut out = Vec::new();
    if i.verdict == Verdict::Go {
        out.extend(claude_out);
        out.extend(exec_out);
    } else {
        out.extend(exec_out);
        out.extend(claude_out);
    }
    out
}

/// The paths a slice expects to change: the plan's `touches` and its brief's `touches:` line.
pub(crate) fn touches(p: &ProjectHandle, s: &SliceState) -> Vec<String> {
    let mut out: Vec<String> = s
        .facts
        .planned
        .as_ref()
        .map(|pl| pl.touches.clone())
        .unwrap_or_default();
    let rel = format!("{}/{}.md", p.config.paths.briefs.trim_end_matches('/'), s.id.raw);
    if let Ok(text) = std::fs::read_to_string(crate::paths::project_path(p, &rel))
        && let Ok(b) = caster_formats::brief::parse(&text)
    {
        out.extend(b.touches);
    }
    out.retain(|t| !t.trim().is_empty());
    out.sort();
    out.dedup();
    out
}

/// Whether two `touches` lists overlap, by the literal prefixes of their globs (architecture §6.6): it errs toward
/// overlap.
pub(crate) fn overlaps(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| {
        let px = literal_prefix(x);
        b.iter().any(|y| {
            let py = literal_prefix(y);
            px.starts_with(&py) || py.starts_with(&px)
        })
    })
}

/// A glob's text before its first wildcard, with `\` as `/` and no leading `./`.
fn literal_prefix(glob: &str) -> String {
    let g = glob.trim().replace('\\', "/");
    let g = g.trim_start_matches("./");
    let end = g.find(['*', '?', '[', '{']).unwrap_or(g.len());
    g[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::derive::derive_all;
    use crate::evidence::RunEvidence;
    use caster_contracts::config::{ProjectConfig, ProjectExecutor};
    use caster_contracts::exec::RunLock;
    use caster_contracts::flow::{Plan, PlannedSlice};
    use caster_contracts::ledger::{
        ActKind, CutEvent, Event, LaneReported, LaneStarted, LedgerLine, OwnerAct, Provenance, Role, Source,
        TtyProvenance,
    };
    use caster_contracts::report::{Accepted, LaneReport};
    use caster_contracts::review::{Finding, Review};
    use caster_core::conventions::Conventions;
    use caster_core::ids::IdGrammar;
    use caster_io::gitx::{CommitInfo, RefInfo};
    use caster_op::{ConfigSource, fakes};
    use chrono::Duration;

    /// Synthetic evidence for the ranking cases; SHAs are fixed hex strings.
    struct World {
        dir: tempfile::TempDir,
        cfg: ProjectConfig,
        e: Evidence,
    }

    impl World {
        fn new() -> Self {
            let mut cfg = ProjectConfig::default();
            cfg.git.integration_branch = "main".into();
            let mut e = Evidence::default();
            e.integration.branch = "main".into();
            e.remote_known = true;
            e.plan = Some(Plan::default());
            Self {
                dir: tempfile::tempdir().unwrap(),
                cfg,
                e,
            }
        }

        fn now() -> DateTime<Utc> {
            fakes::epoch()
        }

        fn plan(&mut self, id: &str, touches: &[&str], executor: &str) -> &mut Self {
            let mut s = PlannedSlice::default();
            s.id = id.into();
            s.title = format!("slice {id}");
            s.touches = touches.iter().map(|t| t.to_string()).collect();
            s.executor = executor.into();
            self.e.plan.as_mut().unwrap().slice.push(s);
            self
        }

        fn brief(&mut self, id: &str) -> &mut Self {
            self.e.briefs.push(id.into());
            self
        }

        /// One more lane commit `sha` on the slice's Agent lane branch (it becomes the head).
        fn lane(&mut self, id: &str, sha: &str) -> &mut Self {
            self.lane_on(&format!("worktree-agent-{}", id.to_lowercase()), id, sha)
        }

        /// One more lane commit `sha` for slice `id` on lane branch `branch` (it becomes the head).
        fn lane_on(&mut self, branch: &str, id: &str, sha: &str) -> &mut Self {
            let name = format!("refs/heads/{branch}");
            let mut c = CommitInfo::default();
            c.sha = sha.into();
            c.subject = format!("{id}: lane work");
            c.when = Some(Self::now() - Duration::minutes(30));
            self.e
                .lane_commits
                .entry(name.clone())
                .or_default()
                .insert(0, c.clone());
            self.e.refs.retain(|r| r.name != name);
            let mut r = RefInfo::default();
            r.name = name;
            r.sha = sha.into();
            r.subject = c.subject;
            r.when = c.when;
            self.e.refs.push(r);
            self
        }

        fn event(&mut self, minutes_ago: i64, event: Event) -> &mut Self {
            let src = Source::cli("test", Role::Orchestrator);
            self.e.ledger.push(LedgerLine::new(
                Self::now() - Duration::minutes(minutes_ago),
                src,
                event,
            ));
            self
        }

        /// An accepted report at `sha`: the slice is built.
        fn built(&mut self, id: &str, sha: &str) -> &mut Self {
            let mut report = LaneReport::default();
            report.sha = sha.into();
            report.accepted = Accepted::Yes;
            let mut r = LaneReported::default();
            r.id = id.into();
            r.report = report;
            self.event(20, Event::LaneReported(r))
        }

        fn started(&mut self, id: &str, agent: &str) -> &mut Self {
            let mut s = LaneStarted::default();
            s.id = Some(id.into());
            s.agent_id = agent.into();
            s.branch = format!("worktree-agent-{}", id.to_lowercase());
            self.event(50, Event::LaneStarted(s))
        }

        fn review(&mut self, id: &str, sha: &str, undecided: u32) -> &mut Self {
            let mut r = Review::default();
            r.id = id.into();
            r.sha = sha.into();
            r.findings = (1..=undecided)
                .map(|n| {
                    let mut f = Finding::default();
                    f.n = n;
                    f
                })
                .collect();
            self.e.reviews.insert(id.to_lowercase(), r);
            self
        }

        fn owner(&mut self, kind: ActKind) -> &mut Self {
            let mut a = OwnerAct::default();
            a.act = kind;
            a.provenance = Some(Provenance::Tty(TtyProvenance::default()));
            self.event(5, Event::OwnerAct(a))
        }

        fn rank(&self, verdict: Verdict) -> Vec<NextAction> {
            let g = IdGrammar::from_cfg(&self.cfg.ids).unwrap();
            let c = Conventions::from_cfg(&self.cfg.commits, &g).unwrap();
            let mut e = self.e.clone();
            e.config = self.cfg.clone();
            let slices = derive_all(&e, &g, &c, Self::now());
            let root = self.dir.path().to_path_buf();
            let ctx = fakes::ctx(&root);
            let p = ProjectHandle::new(
                self.cfg.clone(),
                ConfigSource::MainRoot,
                root.clone(),
                root.clone(),
                root.join("ops"),
            );
            rank(&Inputs {
                ctx: &ctx,
                project: &p,
                evidence: &e,
                slices: &slices,
                questions: &[],
                waiting: &[],
                verdict,
                now: Self::now(),
            })
        }
    }

    fn kinds(actions: &[NextAction]) -> Vec<(ActionKind, String)> {
        actions
            .iter()
            .map(|a| (a.kind, a.id.clone().unwrap_or_default()))
            .collect()
    }

    fn of(actions: &[NextAction], id: &str) -> Vec<ActionKind> {
        actions
            .iter()
            .filter(|a| a.id.as_deref() == Some(id))
            .map(|a| a.kind)
            .collect()
    }

    #[test]
    fn next_ranks_every_tier_in_order() {
        let mut w = World::new();
        w.e.integration.ahead = 2;
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa")
            .built("G1-S1", "1111111aaaa");
        w.review("G1-S1", "1111111aaaa", 0);
        w.plan("G1-S2", &[], "")
            .brief("G1-S2")
            .lane("G1-S2", "2222222bbbb")
            .built("G1-S2", "2222222bbbb");
        w.review("G1-S2", "2222222bbbb", 2);
        w.plan("G1-S3", &[], "")
            .brief("G1-S3")
            .lane("G1-S3", "3333333cccc")
            .built("G1-S3", "3333333cccc");
        w.plan("G1-S4", &["src/a/**"], "")
            .brief("G1-S4")
            .started("G1-S4", "a4a4a4a");
        let mut cut = CutEvent::default();
        cut.lanes = vec!["G1-S4".into()];
        w.event(10, Event::Cut(cut));
        w.plan("G1-S5", &["src/b/**"], "").brief("G1-S5");
        w.plan("G1-S6", &[], "");
        let a = w.rank(Verdict::Go);
        assert_eq!(
            kinds(&a),
            [
                (ActionKind::Push, String::new()),
                (ActionKind::Merge, "G1-S1".into()),
                (ActionKind::Decide, "G1-S2".into()),
                (ActionKind::Review, "G1-S3".into()),
                (ActionKind::Relaunch, "G1-S4".into()),
                (ActionKind::Launch, "G1-S5".into()),
                (ActionKind::Brief, "G1-S6".into()),
            ]
        );
        let ranks: Vec<u32> = a.iter().map(|x| x.rank).collect();
        assert_eq!(ranks, [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(a[0].do_.cmd.as_deref(), Some("caster push"));
        assert_eq!(a[1].do_.agent.as_deref(), Some("caster:merger"));
        assert_eq!(a[5].do_.tool.as_deref(), Some("lane_plan"));
    }

    #[test]
    fn next_waits_for_unmerged_dependencies() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "");
        w.plan("G1-S2", &[], "");
        w.plan("G1-S3", &[], "").brief("G1-S3");
        w.plan("G1-S4", &[], "");
        for (id, deps) in [
            ("G1-S2", vec!["G1-S1"]),
            ("G1-S3", vec!["G1-S1"]),
            ("G1-S4", vec!["G9-S9"]),
        ] {
            let p = w.e.plan.as_mut().unwrap();
            let s = p.slice.iter_mut().find(|s| s.id == id).unwrap();
            s.depends = deps.into_iter().map(str::to_string).collect();
        }
        let a = w.rank(Verdict::Go);
        assert_eq!(
            kinds(&a),
            [(ActionKind::Brief, "G1-S1".to_string())],
            "no brief or launch for a slice whose dependency has not merged"
        );
        let g = IdGrammar::from_cfg(&w.cfg.ids).unwrap();
        let c = Conventions::from_cfg(&w.cfg.commits, &g).unwrap();
        let mut e = w.e.clone();
        e.config = w.cfg.clone();
        let slices = derive_all(&e, &g, &c, World::now());
        let waits: Vec<(&str, Stage, Vec<&str>)> = waiting(&slices)
            .into_iter()
            .map(|(s, on)| (s.id.raw.as_str(), s.row.stage, on))
            .collect();
        assert_eq!(
            waits,
            [
                ("G1-S2", Stage::Planned, vec!["G1-S1"]),
                ("G1-S3", Stage::Briefed, vec!["G1-S1"]),
                ("G1-S4", Stage::Planned, vec!["G9-S9"]),
            ],
            "an unknown dependency never merges, so its slice waits too"
        );
    }

    #[test]
    fn next_push_owed_comes_first() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "").brief("G1-S1");
        assert_eq!(kinds(&w.rank(Verdict::Go))[0].0, ActionKind::Launch);
        w.e.integration.ahead = 1;
        let a = w.rank(Verdict::Go);
        assert_eq!(a[0].kind, ActionKind::Push);
        assert_eq!(a[0].why, "1 commit on main not on origin/main");
    }

    #[test]
    fn next_hold_stops_launches_and_briefs() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa")
            .built("G1-S1", "1111111aaaa");
        w.plan("G1-S2", &[], "").brief("G1-S2");
        w.plan("G1-S3", &[], "");
        w.owner(ActKind::Hold);
        let a = w.rank(Verdict::Go);
        assert_eq!(
            kinds(&a),
            [(ActionKind::Review, "G1-S1".to_string())],
            "reviews go on during a hold"
        );
        w.owner(ActKind::Go);
        let a = w.rank(Verdict::Go);
        assert_eq!(of(&a, "G1-S2"), [ActionKind::Launch]);
        assert_eq!(of(&a, "G1-S3"), [ActionKind::Brief]);
    }

    #[test]
    fn next_budget_slow_routes_executors_first_and_hold_launches_none() {
        let mut w = World::new();
        let mut x = ProjectExecutor::default();
        x.enabled = true;
        w.cfg.executors.insert("helper".into(), x);
        w.plan("G1-S1", &["src/a/**"], "").brief("G1-S1");
        w.plan("G1-S2", &["src/b/**"], "helper").brief("G1-S2");
        let go = w.rank(Verdict::Go);
        assert_eq!(
            kinds(&go),
            [
                (ActionKind::Launch, "G1-S1".to_string()),
                (ActionKind::LaunchExecutor, "G1-S2".to_string())
            ]
        );
        let slow = w.rank(Verdict::Slow);
        assert_eq!(
            kinds(&slow),
            [
                (ActionKind::LaunchExecutor, "G1-S2".to_string()),
                (ActionKind::Launch, "G1-S1".to_string())
            ]
        );
        assert!(slow[1].why.contains("budget slow"), "{}", slow[1].why);
        assert_eq!(slow[0].do_.cmd.as_deref(), Some("caster run G1-S2 --executor helper"));
        assert_eq!(slow[0].do_.background, Some(true));
        let hold = w.rank(Verdict::Hold);
        assert_eq!(kinds(&hold), [(ActionKind::LaunchExecutor, "G1-S2".to_string())]);
    }

    #[test]
    fn next_cut_lane_is_resumed_or_relaunched() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "").brief("G1-S1").started("G1-S1", "a1a1a1a");
        let mut cut = CutEvent::default();
        cut.lanes = vec!["G1-S1".into()];
        w.event(10, Event::Cut(cut));
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::Relaunch, "G1-S1".to_string())]);
        assert_eq!(a[0].do_.agent.as_deref(), Some("caster:lane"));
        assert_eq!(a[0].do_.args, Some(json!({"id": "G1-S1"})));
        assert!(a[0].why.contains("lane cut"), "{}", a[0].why);
    }

    #[test]
    fn next_cut_workflow_lane_resumes_only_a_recorded_run() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane_on("worktree-wf_42", "G1-S1", "1111111aaaa");
        let mut cut = CutEvent::default();
        cut.lanes = vec!["G1-S1".into()];
        w.event(10, Event::Cut(cut));

        // No recorded run: no guessed or empty resumeFromRunId, and the why says to look the run up.
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::Resume, "G1-S1".to_string())]);
        assert_eq!(a[0].do_.tool.as_deref(), Some("Workflow"));
        assert_eq!(a[0].do_.args, None, "{:?}", a[0].do_);
        assert!(a[0].why.contains("run ID unknown"), "{}", a[0].why);
        assert!(a[0].why.contains("worktree-wf_42"), "{}", a[0].why);

        // A recorded run is resumed as is.
        let mut lane = caster_contracts::state::LaneInfo::default();
        lane.id = Some("G1-S1".into());
        lane.kind = caster_contracts::config::LaneKind::Workflow;
        lane.run_id = Some("run-7".into());
        lane.state = "cut".into();
        w.e.lanes.push(lane);
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::Resume, "G1-S1".to_string())]);
        assert_eq!(a[0].do_.args, Some(json!({"resumeFromRunId": "run-7"})));
        assert_eq!(a[0].why, "workflow lane cut; its agents restart");
    }

    #[test]
    fn next_stale_review_asks_for_a_new_review_not_a_merge() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa")
            .built("G1-S1", "1111111aaaa");
        w.review("G1-S1", "1111111aaaa", 0);
        assert_eq!(of(&w.rank(Verdict::Go), "G1-S1"), [ActionKind::Merge]);
        w.lane("G1-S1", "2222222bbbb");
        let a = w.rank(Verdict::Go);
        assert_eq!(of(&a, "G1-S1"), [ActionKind::Review]);
        assert_eq!(a[0].why, "lane moved to 2222222 after the review at 1111111");
        assert_eq!(a[0].do_.tool.as_deref(), Some("review_packet"));
    }

    #[test]
    fn next_overlapping_touches_hold_a_launch_back() {
        let mut w = World::new();
        w.plan("G1-S1", &["src/parser/**"], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        w.plan("G1-S2", &["src/parser/lex.rs"], "").brief("G1-S2");
        w.plan("G1-S3", &["docs/**"], "").brief("G1-S3");
        w.plan("G1-S4", &["docs/guide.md"], "").brief("G1-S4");
        let a = w.rank(Verdict::Go);
        assert!(of(&a, "G1-S2").is_empty(), "overlaps the running G1-S1");
        assert_eq!(of(&a, "G1-S3"), [ActionKind::Launch]);
        assert!(of(&a, "G1-S4").is_empty(), "overlaps G1-S3, launched just before");
    }

    #[test]
    fn next_dead_run_is_checked() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "helper").brief("G1-S1");
        let mut lock = RunLock::default();
        lock.pid = 4242;
        lock.started_at = World::now() - Duration::minutes(90);
        let run = RunEvidence {
            executor: "helper".into(),
            id: "G1-S1".into(),
            lock: Some(lock),
            alive: false,
            ..RunEvidence::default()
        };
        w.e.runs.push(run);
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::CheckRun, "G1-S1".to_string())]);
        assert_eq!(a[0].why, "helper run died with no commits");
        assert_eq!(a[0].do_.cmd.as_deref(), Some("caster run G1-S1 --executor helper"));
    }

    #[test]
    fn state_touches_overlap_by_literal_prefix() {
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(overlaps(&v(&["src/parser/**"]), &v(&["src/parser/lex.rs"])));
        assert!(overlaps(&v(&["src/**"]), &v(&["src/parser/lex.rs"])));
        assert!(!overlaps(&v(&["src/parser/**"]), &v(&["tests/cli.rs"])));
        assert!(
            overlaps(&v(&["**/*.rs"]), &v(&["docs/a.md"])),
            "an empty prefix overlaps everything"
        );
        assert!(!overlaps(&v(&[]), &v(&["src/a.rs"])));
    }
}
