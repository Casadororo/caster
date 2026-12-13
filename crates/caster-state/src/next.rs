//! `next`: the deterministic ranking of architecture §13, each action with a ready `do` payload (§6.4).
//!
//! The order: push owed, merges ready, findings to decide, proofs to run (the night job first while it is due in the
//! night window, specialists §8; then the slices', §7.3: the review and the merge of a slice whose proof is due wait
//! for its receipt), reviews to run (re-reviews of stale reviews too), cut
//! lanes to resume or relaunch, stalled lanes, launches (none during a hold, at `max_parallel`, when `touches`
//! overlap a running lane or name a machine lease that is held or that a due proof takes ([`Leases`], specialists §8),
//! or past a specialist's own `max_parallel`), briefs to write (the one that has waited longest first, so none
//! starves), and owner questions, which are
//! shown and never acted on: first one card per exam at the integration head that cannot be used and holds work
//! (SP14.c: no proof, review or merge of a slice it holds ranks), the card of a failed night receipt (its `do` the
//! owner's own request to the Head), the card of the proof jobs that wait for the machine by day (its `do` the
//! owner's own `caster machine`, specialists §8), then the ones an engine step waits on (engine §7),
//! each naming the step. A launch or a brief needs every dependency merged; the slices that wait are listed apart
//! ([`waiting`]). A specialist that starts nothing (retired, held by the owner or paused by the engine, R-SPEC-05)
//! gets no action that starts an agent on its slices; its merges stay. A slice its proof blocks (specialists §5.4,
//! `blocked`) gets no review, decision or merge (so no fix): only its proof, for a new lane head, and an owner action,
//! right after the exam cards. A slice whose merge was refused for protected paths at its lane head gets no merge
//! until the owner's Allow covers that refusal (as `owner state` lists it, [`awaiting_allow`]): `merge stage` would
//! refuse it again, and a second such refusal in a row counts as a failed try of the engine's (the first does not:
//! this hold waits for the owner); an owner card names it instead. A slice its
//! latest lane report rejects (`Accepted: no`, `rejected`) gets no review,
//! merge, launch or proof, so no step takes it further: with no diagnosis planned, an owner card names it, after the
//! blocked slices' ([`rejected_cards`]).

use crate::derive::sha7;
use crate::recover;
use crate::{Evidence, SliceState};
use caster_contracts::economy::Verdict;
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::owner::Question;
use caster_contracts::proof::ExamLease;
use caster_contracts::state::{
    ActionDo, ActionKind, DueProof, Flag, MachineCard, MachineJob, NextAction, RebaselineRequest, Stage,
};
use caster_op::ProjectHandle;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// What the ranking reads besides the derived slices.
pub(crate) struct Inputs<'a> {
    pub project: &'a ProjectHandle,
    pub evidence: &'a Evidence,
    pub slices: &'a [SliceState],
    pub questions: &'a [Question],
    /// The engine's steps that wait on the owner's answers (engine §7).
    pub waiting: &'a [StepRecord],
    pub verdict: Verdict,
    /// The specialists that start nothing, by ID ([`crate::engine::stopped_specialists`], R-SPEC-05).
    pub stopped: &'a BTreeMap<String, String>,
    /// The slices whose proof step is due (specialists §7.3): no review or merge of theirs ranks before it.
    pub proof: &'a crate::proof::ProofView,
    /// The machine leases (specialists §8, [`leases`]): what holds each, and what each slice and due proof takes.
    pub leases: &'a Leases,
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

/// Whether slice `s`'s receipt for its lane head holds runs that ended `env_changed` (specialists §6.5) under a
/// fingerprint measured whole that the engine has not re-measured on the integration head yet: the merge excuses
/// them only once it has (`caster_merge`'s proof judge), so the merge waits for that re-measure, which the engine
/// starts on its own, instead of failing its attempts.
fn env_waits(i: &Inputs, s: &SliceState) -> bool {
    env_waits_at(i.evidence, &i.proof.integration, s)
}

/// [`env_waits`] on the evidence `e` and the integration head `integration`, for `owner state`'s rows too.
pub(crate) fn env_waits_at(e: &Evidence, integration: &str, s: &SliceState) -> bool {
    let id = s.id.raw.as_str();
    let lane = s.facts.lane_head.as_deref().unwrap_or("");
    let receipt = e
        .receipts
        .for_pair(id, lane, integration)
        .or_else(|| e.receipts.latest(id, lane));
    receipt.is_some_and(|r| {
        r.items
            .iter()
            .any(|x| !x.report && x.result == caster_contracts::proof::ItemResult::EnvChanged)
            && !caster_io::receipts::fingerprint_failed(&r.fingerprint)
            && !e.receipts.measured_under(
                caster_core::proof::REMEASURE,
                &caster_io::receipts::fingerprint_digest(&r.fingerprint),
            )
    })
}

/// Where a slice's rebaseline stands at its lane head (specialists §6.5), as the merge judges it
/// (`caster_merge`'s `REBASELINE_PENDING`): what [`rebaseline_at`] reads.
pub(crate) enum Rebaseline {
    /// Its plan entry rebaselines nothing.
    None,
    /// These items ran in no run the receipt that stands holds: nothing to accept (`PROOF_MISSING`).
    Unrun(Vec<String>),
    /// The owner accepted its candidates at the lane head (sha8) and for the receipt that stands.
    Accepted(String),
    /// No accept counts, and the slice's open `REBASELINE_PENDING` refusal of the receipt that stands names its lane
    /// head: the items, the refused commit, the receipt and when it was refused (`owner state`'s row, SP19.f).
    Pending(RebaselineRequest),
    /// No accept counts, and no open `REBASELINE_PENDING` refusal recorded after the receipt that stands names its
    /// lane head yet (none, or one of an older receipt): the items.
    Unrefused(Vec<String>),
}

/// [`rebaseline_at`] on the ranking's inputs.
fn rebaseline_of(i: &Inputs, s: &SliceState) -> Rebaseline {
    rebaseline_at(i.evidence, &i.proof.integration, s)
}

/// Where the rebaseline of slice `s` stands ([`Rebaseline`]): its plan entry's items, the receipt that stands for its
/// lane head (the one for the pair with `integration`, else the newest of the lane head, which stands when no proof is
/// due), and the ledger's accepts and refusals, read with the merge's rules (`caster_core::proof::rebaseline_unrun`,
/// `caster_core::owner::accepted_rebaseline`, `caster_core::owner::rebaseline_refusal`). `next`'s cards and
/// `owner state`'s `rebaseline` read this one rule.
pub(crate) fn rebaseline_at(e: &Evidence, integration: &str, s: &SliceState) -> Rebaseline {
    let mut items: Vec<String> = Vec::new();
    for x in s
        .facts
        .planned
        .iter()
        .flat_map(|p| p.rebaseline.iter())
        .map(|x| x.trim())
    {
        if !x.is_empty() && !items.iter().any(|i| i == x) {
            items.push(x.to_string());
        }
    }
    if items.is_empty() {
        return Rebaseline::None;
    }
    let id = s.id.raw.as_str();
    let lane = s.facts.lane_head.as_deref().unwrap_or("");
    let receipt = e
        .receipts
        .for_pair(id, lane, integration)
        .or_else(|| e.receipts.latest(id, lane));
    let unrun = caster_core::proof::rebaseline_unrun(&items, receipt);
    if !unrun.is_empty() {
        return Rebaseline::Unrun(unrun);
    }
    if receipt.is_some_and(|r| caster_core::owner::accepted_rebaseline(&e.ledger, id, lane, r)) {
        return Rebaseline::Accepted(sha8(lane));
    }
    let refused = receipt.and_then(|r| {
        caster_core::owner::rebaseline_refusal(&e.ledger, id, r)
            .filter(|f| !lane.is_empty() && crate::derive::sha_eq(f.sha.trim(), lane))
            .map(|f| (r, f))
    });
    let Some((r, f)) = refused else {
        return Rebaseline::Unrefused(items);
    };
    let mut w = RebaselineRequest::default();
    w.id = id.to_string();
    w.items = items;
    // The refusal's own commit (the merge records the lane head in full): an accept counts only for that one
    // (`caster_core::owner::accepted_rebaseline`).
    w.sha = f.sha.trim().to_ascii_lowercase();
    w.step = r.step.clone();
    w.subject = r.subject.clone();
    // The refusal's own line: `rebaseline_refusal` answers with a reference into the ledger.
    w.at = e
        .ledger
        .iter()
        .rfind(|l| matches!(&l.event, caster_contracts::ledger::Event::MergeRefused(m) if std::ptr::eq(m, f)))
        .map(|l| l.ts)
        .unwrap_or_default();
    Rebaseline::Pending(w)
}

/// The first eight characters of a commit: the sha8 an accept is typed with.
fn sha8(sha: &str) -> String {
    sha.trim().chars().take(8).collect()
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

    // 2. Merges ready: reviewed, review not stale, every finding decided, no proof due, not blocked, and no exam at
    //    the integration head that cannot be used guarding its work (SP14.c: the merge refuses it, `EXAM_INVALID`).
    //    A slice whose plan entry rebaselines items (specialists §6.5, [`rebaseline_of`]) merges once the owner
    //    accepted their candidates for its lane head; before any `REBASELINE_PENDING` refusal of that head, its merge
    //    is offered once so the merge records the commit the owner's accept binds to (another `why`, so that expected
    //    refusal is no failure of the accepted merge's attempts). It waits for the owner otherwise, below.
    let proof_due = |s: &SliceState| i.proof.due.contains_key(&s.id.raw);
    let blocked = |s: &SliceState| s.row.flags.contains(&Flag::Blocked);
    let held = |s: &SliceState| i.proof.held.contains_key(&s.id.raw);
    // A merge refused for protected paths at the lane head waits for the owner's Allow (`owner state`'s card): a merge
    // started meanwhile is refused again, and a second such refusal in a row counts as a failed try of the engine's.
    // A receipt that waits for the environment's re-measure ([`env_waits`]) waits for it here too.
    let allow = awaiting_allow(cfg, &e.ledger, i.slices);
    let would_merge = |s: &SliceState| merge_ready(s) && !proof_due(s) && !blocked(s) && !held(s) && !env_waits(i, s);
    let mergeable = |s: &SliceState| would_merge(s) && !allow.contains_key(&s.id.raw);
    for s in i.slices.iter().filter(|s| mergeable(s)) {
        let f = s.facts.findings;
        let mut why = format!(
            "reviewed at {}, {f}/{f} decided",
            sha7(s.facts.review_sha.as_deref().unwrap_or(""))
        );
        match rebaseline_of(i, s) {
            Rebaseline::None => {}
            Rebaseline::Accepted(sha) => why.push_str(&format!("; the owner accepted its rebaseline at {sha}")),
            Rebaseline::Unrefused(items) => why.push_str(&format!(
                "; rebaselines {}: the merge records the commit the owner's accept binds to",
                items.join(", ")
            )),
            Rebaseline::Unrun(_) | Rebaseline::Pending(..) => continue,
        }
        out.push(action(
            ActionKind::Merge,
            Some(&s.id.raw),
            caster_io::text::one_line(&why, 300),
            cmd(format!("caster merge stage {}", s.id.raw)),
        ));
    }

    // 3. Findings to decide.
    for s in i
        .slices
        .iter()
        .filter(|s| s.row.stage == Stage::Reviewed && s.row.flags.contains(&Flag::Undecided) && !blocked(s))
    {
        out.push(action(
            ActionKind::Decide,
            Some(&s.id.raw),
            format!("{} of {} findings undecided", s.facts.undecided.len(), s.facts.findings),
            agent_via_tool(None, "review_digest", json!({"id": s.id.raw})),
        ));
    }

    // 4. Proofs to run (specialists §7.3): a built slice whose lane head has no receipt for the integration head,
    //    and whose selection runs something. Only the engine runs one (its worker is no op), so the action names no
    //    command. Its review and its merge wait for the receipt, whatever its label. A blocked slice's proof stays:
    //    a new lane head (the owner's own fix) is measured, and a passing receipt lifts the block. One whose machine
    //    lease another slice's work holds (specialists §8) says so; the engine starts it once the lease is free. The
    //    night job comes first (specialists §8, `ProofView::night_why`): due in the night window, it runs the quiet
    //    items on the integration head and goes before the slices' proofs for the one proof job at a time; it names
    //    no slice.
    if let Some(mut why) = i.proof.night_why() {
        if let Some(wait) = i.leases.night_waits() {
            why.push_str(&format!("; waits for {wait}"));
        }
        out.push(action(ActionKind::Proof, None, why, ActionDo::default()));
    }
    for s in i.slices.iter().filter(|s| proof_due(s)) {
        if let Some(mut why) = i.proof.why(&s.id.raw) {
            if let Some(wait) = i.leases.proof_waits(&s.id.raw) {
                why.push_str(&format!("; waits for {wait}"));
            }
            if let Some(takes) = i.leases.machine.get(&s.id.raw) {
                why.push_str(&format!("; waits for {}", i.proof.machine_wait(takes)));
            }
            out.push(action(ActionKind::Proof, Some(&s.id.raw), why, ActionDo::default()));
        }
    }

    // 5. Reviews to run, re-reviews of stale reviews included; none of a blocked slice, whose fix cannot run, nor of a
    //    held one, whose proof cannot run yet.
    for s in i
        .slices
        .iter()
        .filter(|s| review_due(s) && !proof_due(s) && !blocked(s) && !held(s))
    {
        let head = sha7(s.facts.lane_head.as_deref().unwrap_or(""));
        let reviewed = sha7(s.facts.review_sha.as_deref().unwrap_or(""));
        let covered = s.facts.fixed_sha.as_deref().or(s.facts.review_sha.as_deref());
        let moved = covered.is_none_or(|c| {
            !s.facts
                .lane_head
                .as_deref()
                .is_some_and(|h| crate::derive::sha_eq(c, h))
        });
        let why = if s.row.flags.contains(&Flag::StaleReview) && !moved {
            // The lane did not move: its newest receipt failed, and the review carries no finding of the proof's.
            format!("the proof failed at {head} after the review at {reviewed}")
        } else if s.row.flags.contains(&Flag::StaleReview) {
            format!("lane moved to {head} after the review at {reviewed}")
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

    // 6. Cut lanes to resume or relaunch.
    for s in i.slices.iter().filter(|s| s.row.flags.contains(&Flag::Cut)) {
        out.push(recover::lane_action(e, s));
    }

    // 7. Stalled lanes.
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
    // 8. Launches.
    out.extend(launches(i));

    // 9. Briefs to write, the one that has waited longest first ([`ready_since`]), then in ID order. Briefs rank last,
    //    so in ID order alone the slices of a track that sorts late waited behind every other track's briefs for as
    //    long as those kept coming (acceptance pass 9: SUM0-S1 never started while three other fronts worked).
    let hold = caster_core::owner::hold_state(&e.ledger);
    let blocks = |role: &str| hold.active && cfg.owner.hold_blocks.iter().any(|b| b.trim() == role);
    if !blocks("brief-writer") {
        // A slice its own lane rejected goes back to the brief step once, first (engine §3.2, [`rebrief_due`]).
        for s in i.slices.iter().filter(|s| rebrief_due(e, s, i.slices)) {
            out.push(action(
                ActionKind::Brief,
                Some(&s.id.raw),
                REBRIEF_WHY.to_string(),
                agent_prompt(
                    "caster:brief-writer",
                    format!("Brief {} again: its lane rejected the brief.", s.id.raw),
                ),
            ));
        }
        let mut ready: Vec<&SliceState> = i
            .slices
            .iter()
            .filter(|s| s.row.stage == Stage::Planned && unmet_depends(s, i.slices).is_empty())
            .collect();
        // Stable: the slices come in ID order, which breaks a tie.
        ready.sort_by_key(|s| ready_since(s, i.slices));
        for s in ready {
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

    // 10. Owner cards, questions and gates waiting: shown, never acted on. First one card per exam at the integration
    //     head that cannot be used and holds work (SP14.c): only the owner fixes it. Then the slices their proof
    //     blocks (no agent works on them until the owner acts), then the slices that would merge but rebaseline items,
    //     then the rejected slices with no diagnosis planned, then the questions, those an engine step waits on first,
    //     each naming the step (engine §7). The card of a failed night receipt comes right after the exams'.
    out.extend(exam_cards(i));
    out.extend(night_card(i));
    out.extend(night_window_card(i));
    out.extend(machine_card(i));
    for s in i.slices.iter().filter(|s| blocked(s)) {
        let b = crate::proof::blocked(&s.id.raw, e.receipts.of(&s.id.raw));
        let heads: Vec<&str> = b.iter().flat_map(|b| b.heads.iter()).map(|h| sha7(h)).collect();
        let mut why = format!(
            "blocked: its proof failed at {} since it last passed; the engine no longer fixes it",
            heads.join(", ")
        );
        if let Some(f) = b.as_ref().filter(|b| !b.failing.is_empty()) {
            why.push_str(&format!(" (failing: {})", f.failing.join("; ")));
        }
        out.push(action(
            ActionKind::AskOwner,
            Some(&s.id.raw),
            why,
            cmd(format!("caster slice show {}", s.id.raw)),
        ));
    }
    // A slice that would merge but waits for the owner, one card per act, in the order the merge judges them: first
    // the Allow its protected refusal at the lane head waits for (the merge checks protected paths before the proof),
    // then its rebaseline (specialists §6.5): the merge refuses it `REBASELINE_PENDING` at its lane head until the
    // owner's accept of their candidate goldens, or `PROOF_MISSING` while one of them ran in no proof job (nothing to
    // accept), so no agent and no engine step merges it meanwhile. A slice waiting for both shows both: the Allow
    // alone lets the merge refuse the rebaseline next, the accept alone leaves the protected refusal. A due proof, a
    // block and a held exam have their own reasons and cards.
    for s in i.slices.iter().filter(|s| would_merge(s)) {
        let id = &s.id.raw;
        if let Some(r) = allow.get(id) {
            out.push(action(
                ActionKind::AskOwner,
                Some(id),
                caster_io::text::one_line(
                    &format!(
                        "merge refused at {} for protected paths ({}): it waits for the owner's allow-protected bound \
                         to that commit, and no merge runs until then",
                        sha7(&r.sha),
                        r.paths.join(", ")
                    ),
                    300,
                ),
                cmd(format!("caster merge plan {id}")),
            ));
        }
        let (why, d) = match rebaseline_of(i, s) {
            Rebaseline::Pending(w) => (
                format!(
                    "rebaselines {}: the candidate goldens its proof kept at {} wait for your accept                      (REBASELINE_PENDING); look at them with `caster proof show {id}`",
                    w.items.join(", "),
                    sha8(&w.sha)
                ),
                cmd(format!("caster baseline accept {id} {}", sha8(&w.sha))),
            ),
            Rebaseline::Unrun(items) => (
                format!(
                    "rebaselines {}, which ran in no proof job (a quiet item, or one the exam at the integration head \
                     does not define): there is no candidate golden to accept, so the merge refuses it \
                     (PROOF_MISSING) until the plan entry drops them",
                    items.join(", ")
                ),
                cmd(format!("caster merge plan {id}")),
            ),
            _ => continue,
        };
        out.push(action(
            ActionKind::AskOwner,
            Some(id),
            caster_io::text::one_line(&why, 300),
            d,
        ));
    }
    let rebriefs: BTreeSet<String> = out
        .iter()
        .filter(|a| a.kind == ActionKind::Brief)
        .filter_map(|a| a.id.clone())
        .collect();
    out.extend(rejected_cards(i.slices, &rebriefs));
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

    // A specialist that starts nothing gets no action that starts an agent or a proof job on its slices (R-SPEC-05):
    // no launch, brief, proof, review, decision, or resume or relaunch of its cut lane. Its merges, the stalled checks
    // and the owner's questions stay (a merge that waits for a receipt waits for the go too); its items still run in
    // other slices' proof jobs.
    out.retain(|a| {
        let starts_an_agent = matches!(
            a.kind,
            ActionKind::Launch
                | ActionKind::Brief
                | ActionKind::Proof
                | ActionKind::Review
                | ActionKind::Decide
                | ActionKind::Resume
                | ActionKind::Relaunch
        );
        !(starts_an_agent
            && a.id
                .as_deref()
                .and_then(|id| crate::engine::specialist_of(cfg, id))
                .is_some_and(|s| i.stopped.contains_key(s)))
    });
    for (n, a) in out.iter_mut().enumerate() {
        a.rank = u32::try_from(n + 1).unwrap_or(u32::MAX);
    }
    out
}

/// One owner card per exam at the integration head that cannot be used and holds a slice (SP14.c,
/// [`crate::proof::ProofView::held`]): its path, its problems, the slices it holds in plan order, and what fixes it.
/// Its `do` is `caster merge plan` of those slices, a read that names each problem and what the exam guards.
fn exam_cards(i: &Inputs) -> Vec<NextAction> {
    let branch = &i.evidence.integration.branch;
    let mut out = Vec::new();
    for (specialist, bad) in &i.proof.invalid {
        let ids: Vec<&str> = i
            .slices
            .iter()
            .filter(|s| i.proof.held.get(&s.id.raw).is_some_and(|by| by.contains(specialist)))
            .map(|s| s.id.raw.as_str())
            .collect();
        if ids.is_empty() {
            continue;
        }
        let problems = shown(&bad.problems.join("; "), 300);
        out.push(action(
            ActionKind::AskOwner,
            None,
            format!(
                "the exam {} at {branch}'s head cannot be used (EXAM_INVALID): {problems}; it holds {}: the \
                 owner fixes the exam or caster.toml on {branch}",
                caster_formats::exam::exam_path(specialist),
                ids.join(", ")
            ),
            cmd(format!("caster merge plan {}", ids.join(" "))),
        ));
    }
    out
}

/// Text a lane or a file wrote, as a card shows it: on one line of at most `n` characters, each invisible or control
/// character left as `?`.
pub(crate) fn shown(t: &str, n: usize) -> String {
    caster_io::text::one_line(t, n)
        .chars()
        .map(|c| if caster_formats::invisible(c) { '?' } else { c })
        .collect()
}

/// The slices whose merge waits for the owner's Allow, by ID: `owner state`'s protected requests
/// ([`crate::owner::protected_requests`]: the latest `PROTECTED_PATH_TOUCHED` refusal no later Allow covers and no
/// merge ended) whose refused commit is the slice's lane head. A lane that moved past the refused commit is judged
/// again, so its merge ranks; an unmerged slice only.
fn awaiting_allow(
    cfg: &caster_contracts::config::ProjectConfig,
    ledger: &[caster_contracts::ledger::LedgerLine],
    slices: &[SliceState],
) -> BTreeMap<String, caster_contracts::state::ProtectedRequest> {
    let requests = crate::owner::protected_requests(cfg, ledger);
    if requests.is_empty() {
        return BTreeMap::new();
    }
    slices
        .iter()
        .filter(|s| s.row.stage != Stage::Merged)
        .filter_map(|s| {
            let head = s.facts.lane_head.as_deref()?;
            let r = requests
                .iter()
                .find(|r| r.id.trim() == s.id.raw && crate::derive::sha_eq(&r.sha, head))?;
            Some((s.id.raw.clone(), r.clone()))
        })
        .collect()
}

/// The `why` of every brief step that briefs a rejected slice again ([`rebrief_due`]), so its retries count as one
/// action's attempts.
pub const REBRIEF_WHY: &str = "rejected: its lane report reads `Accepted: no`; briefed again once, with the report";

/// Whether a slice its own lane rejected goes back to the brief step (docs/design/engine.md §3.2): its latest lane
/// report reads `Accepted: no` (the flag `rejected`), no diagnosis is planned for it, it was not briefed again after an
/// earlier rejection ([`crate::derive::SliceFacts::rebriefed`]: one re-brief per slice; the next rejection is the
/// owner's), no lane started after the report, the re-brief's brief steps did not fail [`REBRIEF_TRIES`] times since
/// it, no review of it is recorded (reviewed work is the owner's to re-plan), and its dependencies merged. The
/// engine's brief step gives the writer the report, removes the rejected lane, and commits the new brief, which
/// supersedes the report; the lane then starts again from the integration head.
fn rebrief_due(e: &Evidence, s: &SliceState, slices: &[SliceState]) -> bool {
    let reported = s.facts.reported_at;
    // A lane started after the report (by hand, outside the engine) is not the rejected one: nothing removes it.
    let restarted = s.facts.started_at.is_some_and(|t| reported.is_none_or(|r| t > r));
    // The re-brief's brief steps that failed since the report: after [`REBRIEF_TRIES`], the owner's card again.
    let failed = e
        .steps
        .iter()
        .filter(|st| {
            st.kind == StepKind::Brief
                && st.state == StepState::Failed
                && st.slice.as_deref() == Some(s.id.raw.as_str())
                && st.action == REBRIEF_WHY
                && st
                    .ended_at
                    .or(st.started_at)
                    .is_none_or(|t| reported.is_none_or(|r| t > r))
        })
        .count();
    s.row.flags.contains(&Flag::Rejected)
        && !s.row.flags.contains(&Flag::Diagnose)
        && !s.facts.rebriefed
        && !restarted
        && failed < REBRIEF_TRIES
        && !crate::derive::has_review(e, &s.id.raw, &s.facts.review_key)
        && unmet_depends(s, slices).is_empty()
}

/// The brief steps a re-brief may fail before the slice is the owner's again: the engine's default `max_attempts`.
const REBRIEF_TRIES: usize = 2;

/// One owner card per slice its latest lane report rejects (`Accepted: no`, the flag `rejected`) with no diagnosis
/// slice planned for it (no `diagnose`; app §2.2's "Rejected" row) and no brief step that briefs it again
/// (`rebriefs`, [`rebrief_due`]). `next` ranks no review, merge, launch or proof of such a slice, so no step takes it
/// further and it waits for the owner. The card names the slice, its report's commit and the report's first deviation,
/// else its first open item, as data; its `do` is `caster slice show <ID>`, which shows the report.
fn rejected_cards(slices: &[SliceState], rebriefs: &BTreeSet<String>) -> Vec<NextAction> {
    let first = |items: &[String]| {
        items
            .iter()
            .map(|x| x.trim())
            .find(|x| !x.is_empty())
            .map(str::to_string)
    };
    slices
        .iter()
        .filter(|s| {
            s.row.flags.contains(&Flag::Rejected)
                && !s.row.flags.contains(&Flag::Diagnose)
                && !rebriefs.contains(&s.id.raw)
        })
        .map(|s| {
            let id = s.id.raw.as_str();
            let report = s.facts.report.as_ref();
            let at = report
                .map(|r| sha7(&r.sha))
                .filter(|x| !x.is_empty())
                .map_or_else(String::new, |x| format!(" at {x}"));
            let said = report
                .and_then(|r| {
                    first(&r.deviations)
                        .map(|d| ("first deviation", d))
                        .or_else(|| first(&r.open).map(|o| ("first open item", o)))
                })
                .map_or_else(
                    || "it gives no deviation or open item".to_string(),
                    |(what, t)| format!("{what}: \"{}\"", shown(&t, 160)),
                );
            action(
                ActionKind::AskOwner,
                Some(id),
                format!(
                    "{id} is rejected: its lane report{at} reads `Accepted: no` ({said}); no diagnosis is planned, \
                     and no step builds, reviews or merges it"
                ),
                cmd(format!("caster slice show {id}")),
            )
        })
        .collect()
}

/// The most slices the night card lists by ID.
const NIGHT_MERGES_MAX: usize = 8;

/// The text of the night card's request, kept to plain words: the item names, slice IDs and commits in it come from
/// the ledger and the exams, and the owner's click runs it in a shell, so anything else (a quote, `$`, a backtick)
/// becomes `?`.
fn plain_words(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " .,:;=@_-/()".contains(c) {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// The owner card of a failed night receipt (specialists §8, [`crate::proof::NightFailure`]): one while the newest
/// night receipt failed, naming the integration head, the runs that failed and the slices merged since the last pass.
/// Its `do` is the owner's own request to the Head, one click away (`caster request head ...`, an owner act): the
/// engine opens no request itself, so every request keeps the owner's provenance (R-OWN-01).
fn night_card(i: &Inputs) -> Option<NextAction> {
    let f = i.proof.night.failed.as_ref()?;
    let since = match &f.passed_at {
        Some(p) => format!("since the last pass at {}", sha7(p)),
        None => "since the first night run (none passed yet)".to_string(),
    };
    let merges = if !f.error.is_empty() {
        format!("the merges {since} cannot be read ({})", f.error)
    } else {
        let mut list: Vec<String> = f.merges.iter().take(NIGHT_MERGES_MAX).cloned().collect();
        if f.merges.len() > NIGHT_MERGES_MAX {
            list.push(format!("and {} more", f.merges.len() - NIGHT_MERGES_MAX));
        }
        let others = match f.others {
            0 => String::new(),
            1 => " and 1 other commit".to_string(),
            n => format!(" and {n} other commits"),
        };
        if !list.is_empty() {
            format!("merges {since}: {}{others}", list.join(", "))
        } else if others.is_empty() {
            format!("no merge {since}")
        } else {
            format!("no merge {since}, only{others}")
        }
    };
    let failing = if f.failing.is_empty() {
        String::new()
    } else {
        format!(" ({})", f.failing.join("; "))
    };
    let head = f.head.get(..8).unwrap_or(&f.head);
    let why = caster_io::text::one_line(
        &plain_words(&format!(
            "the night job failed at {}{failing}; {merges}: the owner may ask the Head to find and fix the cause",
            sha7(&f.head)
        )),
        600,
    );
    let request = caster_io::text::one_line(
        &plain_words(&format!(
            "The night job failed at {head}{failing}; {merges}. Find which change broke it and fix it."
        )),
        600,
    );
    Some(action(
        ActionKind::AskOwner,
        None,
        why,
        cmd(format!("caster request head \"{request}\"")),
    ))
}

/// The owner card of a `[proof] night` that does not read while the exams at the integration head name quiet items:
/// they never run until the owner fixes it.
fn night_window_card(i: &Inputs) -> Option<NextAction> {
    let n = &i.proof.night;
    if n.problem.is_empty() || n.selection.is_empty() {
        return None;
    }
    let mut items: Vec<&str> = n.selection.runs.iter().map(|r| r.item.as_str()).collect();
    items.dedup();
    Some(action(
        ActionKind::AskOwner,
        None,
        caster_io::text::one_line(
            &format!(
                "{}: the quiet items ({}) never run until the owner fixes it in caster.toml",
                n.problem,
                items.join(", ")
            )
            .chars()
            .map(|c| if caster_formats::invisible(c) { '?' } else { c })
            .collect::<String>(),
            400,
        ),
        cmd("caster config get proof.night".into()),
    ))
}

/// The proof jobs that wait for the machine by day (specialists §8), structured: the jobs the engine queued
/// ([`crate::proof::Machine::queue`]) at the pair each is due at, in slice order, then the debt jobs it queued at the
/// integration head (specialists §6.2, `debt@<specialist>`), each with the specialists whose runs take the lease, by
/// ID, and when it was queued; about how long they take, each run its newest earlier duration or
/// else its timeout; whether one takes the display; the night window. A due proof the engine has not queued yet, or
/// one of a specialist that starts nothing (R-SPEC-05), is not on it: an act would not let it run. `None` when no job
/// waits. The owner card of `next` ([`machine_card`]) and `status --full`'s `machine`, which the app shows, read it.
pub(crate) fn machine(i: &Inputs) -> Option<MachineCard> {
    let cfg = &i.project.config;
    let mut card = MachineCard::default();
    let mut runs: Vec<String> = Vec::new();
    for (id, takes) in &i.leases.machine {
        if crate::engine::specialist_of(cfg, id).is_some_and(|sp| i.stopped.contains_key(sp)) {
            continue;
        }
        let Some(due) = i.proof.due.get(id) else { continue };
        let queued = i
            .proof
            .machine
            .queue
            .iter()
            .find(|w| w.slice == *id && w.lane_head == due.lane_head && w.integration == i.proof.integration);
        let Some(since) = queued.and_then(|w| w.since) else {
            continue;
        };
        card.display |= takes.contains(MACHINE_DISPLAY);
        let mut job = MachineJob::default();
        job.slice = id.clone();
        job.since = since;
        for r in &due.selection.runs {
            let lease = i
                .proof
                .exams
                .get(&r.specialist)
                .and_then(|e| e.items.get(&r.item))
                .and_then(|item| item.lease)
                .and_then(lease_token)
                .is_some_and(crate::proof::machine_lease);
            if lease && !job.specialists.contains(&r.specialist) {
                job.specialists.push(r.specialist.clone());
            }
            let args: String = r.args.iter().map(|(k, v)| format!("@{k}={v}")).collect();
            runs.push(format!("{}{args}", r.item));
        }
        job.specialists.sort();
        card.jobs.push(job);
    }
    // A debt job the engine queued (specialists §6.2): no slice, its specialist's regression runs on the integration
    // head itself, waiting as a slice's proof does while the night window is closed and no act at or after its queue
    // time lets it go. The engine runs it whatever pauses its specialist (it starts no agent), so the card shows it.
    let window_open = i.proof.night.opened.is_some();
    for w in i.proof.machine.queue.iter().filter(|_| !window_open) {
        let Some(sp) = crate::proof::debt_of(&w.slice) else {
            continue;
        };
        let Some(since) = w.since else { continue };
        if w.integration.is_empty() || w.integration != i.proof.integration || w.lane_head != w.integration {
            continue;
        }
        // Let go by an act, or under way (started in the window, or let go): it waits for nothing.
        let started = i
            .evidence
            .steps
            .iter()
            .any(|s| s.kind == StepKind::Proof && under_way(s) && s.slice.as_deref() == Some(w.slice.as_str()));
        if started || i.proof.machine.at.is_some_and(|at| since <= at) {
            continue;
        }
        let Some(exam) = i.proof.exams.get(sp) else { continue };
        let sel = crate::proof::regression_runs(exam, sp);
        let takes: BTreeSet<String> = selection_leases(i.proof, &sel)
            .into_iter()
            .filter(|t| crate::proof::machine_lease(t))
            .collect();
        if takes.is_empty() {
            continue;
        }
        card.display |= takes.contains(MACHINE_DISPLAY);
        let mut job = MachineJob::default();
        job.slice = w.slice.clone();
        job.specialists = vec![sp.to_string()];
        job.since = since;
        for r in &sel.runs {
            let args: String = r.args.iter().map(|(k, v)| format!("@{k}={v}")).collect();
            runs.push(format!("{}{args}", r.item));
        }
        card.jobs.push(job);
    }
    if card.jobs.is_empty() {
        return None;
    }
    let secs = caster_io::proofjob::expected_secs(&i.project.ops_dir, &i.evidence.steps, &runs);
    card.minutes = u32::try_from(secs.div_ceil(60)).unwrap_or(u32::MAX).max(1);
    card.night = i.proof.night_window().map(str::to_string);
    Some(card)
}

/// The owner card of the proof jobs that wait for the machine by day (specialists §8): one card for the jobs of
/// [`machine`], in the owner's language ([`caster_core::owner::machine_card`]): the specialists whose runs take the
/// lease, by ID (agents read `next`; the app shows display names), and about how long the jobs take. Its `do` is the
/// owner's own `caster machine`, which lets go the jobs queued by then.
fn machine_card(i: &Inputs) -> Option<NextAction> {
    let card = machine(i)?;
    let mut names: Vec<String> = card.jobs.iter().flat_map(|j| j.specialists.iter().cloned()).collect();
    names.sort();
    names.dedup();
    // A run whose lease cannot be read names no specialist: the card then names the slices.
    if names.is_empty() {
        names = card.jobs.iter().map(|j| j.slice.clone()).collect();
    }
    let loc = caster_core::locale::resolve(&i.project.config);
    let why = caster_core::owner::machine_card(&loc, &names, card.minutes, card.display, card.night.as_deref());
    Some(action(
        ActionKind::AskOwner,
        None,
        caster_io::text::one_line(&why, 400),
        cmd("caster machine".into()),
    ))
}

/// The proofs due that have not started (specialists §7.3, §8), in `next`'s order: the night job while it is due,
/// then each slice's, each with the lease it waits for ([`Leases::proof_waits`], [`Leases::night_waits`]), whether its
/// specialist starts nothing (R-SPEC-05), and else whether by day it waits for the owner's `machine` act
/// ([`Leases::machine`]). One whose proof step is under way is
/// an engine step, not listed here. `status --full`'s `proofs`, which the app shows beside the engine's steps.
pub(crate) fn due_proofs(i: &Inputs) -> Vec<DueProof> {
    let cfg = &i.project.config;
    let started = |slice: Option<&str>| {
        i.evidence
            .steps
            .iter()
            .any(|s| s.kind == StepKind::Proof && under_way(s) && s.slice.as_deref() == slice)
    };
    let mut out = Vec::new();
    if i.proof.night_why().is_some() && !started(None) {
        let mut d = DueProof::default();
        d.lease = i.leases.night_waits().unwrap_or_default();
        out.push(d);
    }
    for s in i.slices.iter().filter(|s| i.proof.due.contains_key(&s.id.raw)) {
        let id = s.id.raw.as_str();
        if started(Some(id)) {
            continue;
        }
        let mut d = DueProof::default();
        d.slice = Some(id.to_string());
        d.lease = i.leases.proof_waits(id).unwrap_or_default();
        // A specialist that starts nothing (R-SPEC-05): its proof is not queued for the machine, so it waits for
        // the specialist, not for an act.
        d.stopped = crate::engine::specialist_of(cfg, id).is_some_and(|sp| i.stopped.contains_key(sp));
        d.machine = !d.stopped && i.leases.machine.contains_key(id);
        out.push(d);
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

/// Since when a planned slice whose dependencies merged has waited for its brief: the latest of its plan commit's
/// time and its dependencies' merge commits' times, as far as the integration branch's commits say. `None` when none
/// of them is known (a plan entry no plan commit names, and no dependency), which sorts first, so it cannot wait
/// behind the briefs that keep coming either.
fn ready_since(s: &SliceState, slices: &[SliceState]) -> Option<chrono::DateTime<chrono::Utc>> {
    let merged = s
        .facts
        .planned
        .iter()
        .flat_map(|p| p.depends.iter())
        .map(|d| d.trim())
        .filter_map(|d| slices.iter().find(|x| x.id.raw == d))
        .filter_map(|x| x.facts.merged_at);
    merged.chain(s.facts.planned_at).max()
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

/// Whether a slice is building on a lane.
fn building_on_lane(s: &SliceState) -> bool {
    s.row.stage == Stage::Building
}

/// The launches: briefed slices that have not started, with their dependencies merged. None of a specialist that
/// starts nothing (retired, held by the owner or paused by the engine: [`Inputs::stopped`], R-SPEC-05), and at most
/// `[specialists.<id>] max_parallel` lanes of one specialist at once beside `[lane] max_parallel` for all: a lane
/// counts while its slice is building (a lane started and not reported, or lane commits) or `lanes.json` has it
/// pending or running, whoever started it. None whose `touches` overlap a building lane's, or name a machine lease
/// that is held or that a due proof takes ([`Leases`]).
fn launches(i: &Inputs) -> Vec<NextAction> {
    let e = i.evidence;
    let cfg = &i.project.config;
    let hold = caster_core::owner::hold_state(&e.ledger);
    let blocks = |role: &str| hold.active && cfg.owner.hold_blocks.iter().any(|b| b.trim() == role);
    let running: Vec<&SliceState> = i.slices.iter().filter(|s| building_on_lane(s)).collect();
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
    // Each specialist's lanes at work: the building slices and the pending lanes, each slice once.
    let specialist = |id: &str| crate::engine::specialist_of(cfg, id).map(str::to_string);
    let lanes: BTreeSet<&str> = running
        .iter()
        .map(|s| s.id.raw.as_str())
        .chain(pending.iter().map(String::as_str))
        .collect();
    let mut per_specialist: BTreeMap<String, usize> = BTreeMap::new();
    for id in lanes.into_iter().filter_map(specialist) {
        *per_specialist.entry(id).or_default() += 1;
    }
    let cap_of = |id: &str| {
        cfg.specialists.get(id).map_or(usize::MAX, |s| {
            usize::try_from(s.max_parallel.max(1)).unwrap_or(usize::MAX)
        })
    };
    let mut busy_touches: Vec<String> = running.iter().flat_map(|s| touches(i.project, s)).collect();
    // The machine leases (specialists §8): those held now (a fix step under way and a running proof job count, not
    // only building lanes), and those a due proof takes, which goes before a new launch on the same token, unless its
    // specialist starts nothing (its proof does not start, R-SPEC-05).
    busy_touches.extend(i.leases.held.keys().cloned());
    busy_touches.extend(i.leases.night.iter().cloned());
    // A proof that waits for the owner's `machine` act reserves nothing: lanes on its token go on by day.
    busy_touches.extend(
        i.leases
            .proofs
            .iter()
            .filter(|(id, _)| specialist(id.as_str()).is_none_or(|sp| !i.stopped.contains_key(&sp)))
            .filter(|(id, _)| !i.leases.machine.contains_key(*id))
            .flat_map(|(_, t)| t.iter().cloned()),
    );
    let mut claude_out: Vec<NextAction> = Vec::new();
    for s in i.slices.iter().filter(|s| {
        s.row.stage == Stage::Briefed
            && !s.row.flags.contains(&Flag::Rejected)
            && !pending.contains(&s.id.raw)
            && unmet_depends(s, i.slices).is_empty()
    }) {
        let owner = specialist(&s.id.raw);
        if owner.as_deref().is_some_and(|id| i.stopped.contains_key(id)) {
            continue;
        }
        if owner
            .as_deref()
            .is_some_and(|id| per_specialist.get(id).copied().unwrap_or(0) >= cap_of(id))
        {
            continue;
        }
        let t = touches(i.project, s);
        if overlaps(&t, &busy_touches) {
            continue;
        }
        if blocks("lane") || i.verdict == Verdict::Hold || claude_busy >= max {
            continue;
        }
        claude_busy += 1;
        if let Some(id) = owner {
            *per_specialist.entry(id).or_default() += 1;
        }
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
    claude_out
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
/// overlap. A token (`@…`, [`is_token`]) names no path: it overlaps only the same token, never a path or a glob.
pub(crate) fn overlaps(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| {
        b.iter().any(|y| match (is_token(x), is_token(y)) {
            (true, true) => x.trim() == y.trim(),
            (false, false) => {
                let (px, py) = (literal_prefix(x), literal_prefix(y));
                px.starts_with(&py) || py.starts_with(&px)
            }
            _ => false,
        })
    })
}

// ───────────────────────────── machine leases (specialists §8)

/// The machine lease a display item or slice takes: a visible, unminimized window.
pub const MACHINE_DISPLAY: &str = "@machine/display";

/// The machine lease a quiet item or slice takes: an idle machine.
pub const MACHINE_QUIET: &str = "@machine/quiet";

/// Whether a `touches` entry is a token, not a path: it begins with `@`. The only tokens are the machine leases
/// ([`MACHINE_DISPLAY`], [`MACHINE_QUIET`]); `slice new` and the engine's plan check refuse any other
/// ([`unknown_tokens`]).
pub fn is_token(t: &str) -> bool {
    t.trim().starts_with('@')
}

/// The `touches` token of an exam item's lease; `None` for a lease this version does not name.
pub fn lease_token(lease: ExamLease) -> Option<&'static str> {
    match lease {
        ExamLease::Display => Some(MACHINE_DISPLAY),
        ExamLease::Quiet => Some(MACHINE_QUIET),
        _ => None,
    }
}

/// The tokens of `touches` that are no machine lease, each trimmed, in order: what `slice new` and the plan check
/// refuse.
pub fn unknown_tokens(touches: &[String]) -> Vec<String> {
    touches
        .iter()
        .map(|t| t.trim())
        .filter(|t| is_token(t) && *t != MACHINE_DISPLAY && *t != MACHINE_QUIET)
        .map(str::to_string)
        .collect()
}

/// The machine leases among `touches`.
fn lease_tokens(touches: &[String]) -> BTreeSet<String> {
    touches
        .iter()
        .map(|t| t.trim())
        .filter(|t| *t == MACHINE_DISPLAY || *t == MACHINE_QUIET)
        .map(str::to_string)
        .collect()
}

/// What holds a machine lease now: a slice's building lane, its fix step under way, or its running proof job.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LeaseHolder {
    pub slice: String,
    pub kind: HolderKind,
}

/// The kind of work that holds a machine lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HolderKind {
    /// A building lane whose `touches` name the token.
    Lane,
    /// A fix step under way (queued, running, waiting on the owner or on a usage limit) whose slice's `touches` name
    /// the token.
    Fix,
    /// A running proof job whose items take the lease.
    Proof,
    /// The night job under way (specialists §8): `@machine/quiet` and its runs' leases. It names no slice.
    Night,
}

impl LeaseHolder {
    pub fn new(slice: &str, kind: HolderKind) -> Self {
        Self {
            slice: slice.to_string(),
            kind,
        }
    }

    /// `G1-S2's lane`, `the fix step of G1-S2`, `the proof job of G1-S2`, `the night job`.
    pub fn words(&self) -> String {
        match self.kind {
            HolderKind::Lane => format!("{}'s lane", self.slice),
            HolderKind::Fix => format!("the fix step of {}", self.slice),
            HolderKind::Proof => format!("the proof job of {}", self.slice),
            HolderKind::Night => "the night job".to_string(),
        }
    }
}

/// The machine leases (specialists §8) as `next` and the engine's plan read them, one reading for both. A token in a
/// slice's `touches` (its plan entry's and its brief's) or an exam item's `lease` takes the lease; two pieces of
/// work that take the same one never run at once:
///
/// - **Holders** ([`Leases::held`]): a building lane, a fix step under way and a running proof job. A proof job's
///   leases are its selected items' (the due selection it was started from, when the slice is still due at the same
///   lane head and integration head; else, erring toward busy, every lease an exam names at the integration head and
///   at the one the job measures, [`crate::proof::ProofView::leases_at`]).
/// - **Launches** wait while their tokens are held, and while a due proof takes them: a waiting proof job goes before
///   a new launch on the same token. A proof of a specialist that starts nothing reserves nothing (R-SPEC-05).
/// - **Proof jobs** wait while another slice's work holds a lease their items take ([`Leases::proof_waits`]).
/// - **Fix steps** wait only for another slice's running proof job, or the night job, holding one of their tokens
///   ([`Leases::fix_waits`]): a proof job lasts minutes and a capture must not be disturbed, while a fix beside a
///   building lane is what it always was.
/// - **The night job** (specialists §8) takes `@machine/quiet` and its runs' leases: due, it reserves them as a due
///   proof does ([`Leases::night`]) and waits while a slice's work holds one ([`Leases::night_waits`]); under way, it
///   holds them ([`HolderKind::Night`]).
/// - **The machine** (specialists §8): a due proof that takes `@machine/display` or `@machine/quiet` waits by day for
///   the owner's `machine` act ([`Leases::machine`]) and reserves nothing meanwhile, so lanes on the same token go on;
///   once let go, or in the night window, it reserves and waits as any due proof.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Leases {
    /// Each lease held now, with what holds it, by token.
    pub held: BTreeMap<String, Vec<LeaseHolder>>,
    /// The leases each slice's `touches` name, by slice ID: only the slices that may work (briefed to reviewed) and
    /// name one.
    pub touches: BTreeMap<String, BTreeSet<String>>,
    /// The leases each due proof takes (its selected items'), by slice ID: only the proofs that take one.
    pub proofs: BTreeMap<String, BTreeSet<String>>,
    /// The leases the due night job takes: `@machine/quiet` and its runs'; empty while it is not due.
    pub night: BTreeSet<String>,
    /// The due proofs that wait for the machine now (specialists §8), by slice ID, each with the machine leases its
    /// items take: by day, with no `machine` act that lets it go ([`crate::proof::ProofView::machine_free`]). Such a
    /// proof reserves nothing for a launch, and the engine starts it only in the night window or once the owner
    /// lets it.
    pub machine: BTreeMap<String, BTreeSet<String>>,
}

impl Leases {
    /// The first of `tokens` that work of another slice than `slice` holds, with what holds it, among the holders
    /// `counts` keeps: "`@machine/display`, which G1-S2's lane holds".
    fn held_by_other(
        &self,
        slice: &str,
        tokens: Option<&BTreeSet<String>>,
        counts: impl Fn(&LeaseHolder) -> bool,
    ) -> Option<String> {
        tokens?.iter().find_map(|t| {
            let who: Vec<String> = self
                .held
                .get(t)?
                .iter()
                .filter(|h| h.slice != slice && counts(h))
                .map(LeaseHolder::words)
                .collect();
            (!who.is_empty()).then(|| format!("`{t}`, which {} holds", who.join(" and ")))
        })
    }

    /// Why the due proof of `slice` waits: a lease its items take that another slice's lane, fix step or proof job
    /// holds. `None` when it may start.
    pub fn proof_waits(&self, slice: &str) -> Option<String> {
        self.held_by_other(slice, self.proofs.get(slice), |_| true)
    }

    /// Why a fix step of `slice` waits: a lease its `touches` name that another slice's running proof job, or the
    /// night job, holds. `None` when it may start.
    pub fn fix_waits(&self, slice: &str) -> Option<String> {
        self.held_by_other(slice, self.touches.get(slice), |h| {
            matches!(h.kind, HolderKind::Proof | HolderKind::Night)
        })
    }

    /// Why the due night job waits: a lease it takes that a slice's lane, fix step or proof job holds. `None` when it
    /// may start, or is not due.
    pub fn night_waits(&self) -> Option<String> {
        let takes = Some(&self.night).filter(|t| !t.is_empty());
        self.held_by_other("", takes, |h| h.kind != HolderKind::Night)
    }
}

/// Whether an engine step is under way: queued, running, or waiting on the owner or on a usage limit.
pub(crate) fn under_way(s: &StepRecord) -> bool {
    matches!(
        s.state,
        StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
    )
}

/// The leases a selection's runs take: each selected item's `lease` in its exam.
fn selection_leases(view: &crate::proof::ProofView, sel: &crate::proof::Selection) -> BTreeSet<String> {
    sel.runs
        .iter()
        .filter_map(|r| view.exams.get(&r.specialist)?.items.get(&r.item)?.lease)
        .filter_map(lease_token)
        .map(str::to_string)
        .collect()
}

/// The machine leases now ([`Leases`]), from the derived slices, the engine's step records and the proof view.
pub(crate) fn leases(i: &Inputs) -> Leases {
    let mut l = Leases::default();
    for s in i.slices.iter().filter(|s| {
        matches!(
            s.row.stage,
            Stage::Briefed | Stage::Building | Stage::Built | Stage::Reviewed
        ) && !s.row.flags.contains(&Flag::Rejected)
    }) {
        let t = lease_tokens(&touches(i.project, s));
        if !t.is_empty() {
            l.touches.insert(s.id.raw.clone(), t);
        }
    }
    for (id, due) in &i.proof.due {
        let t = selection_leases(i.proof, &due.selection);
        if !t.is_empty() {
            l.proofs.insert(id.clone(), t);
        }
    }
    // By day, a proof that takes the machine waits for the owner's act (specialists §8); one whose step is already
    // under way (started in the night window that has closed since, or let go) waits for nothing.
    let started: BTreeSet<&str> = i
        .evidence
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && under_way(s))
        .filter_map(|s| s.slice.as_deref())
        .collect();
    for (id, t) in l.proofs.iter().filter(|(id, _)| !started.contains(id.as_str())) {
        let machine: BTreeSet<String> = t.iter().filter(|t| crate::proof::machine_lease(t)).cloned().collect();
        if !machine.is_empty() && !i.proof.machine_free(id) {
            l.machine.insert(id.clone(), machine);
        }
    }
    // The night job: `@machine/quiet` (its items are quiet by `[nightly]` even with no `lease`) and its runs' leases.
    let night_takes = |sel: &crate::proof::Selection| {
        let mut t = selection_leases(i.proof, sel);
        t.insert(MACHINE_QUIET.to_string());
        t
    };
    if i.proof.night.due {
        l.night = night_takes(&i.proof.night.selection);
    }
    let mut hold = |token: &str, slice: &str, kind: HolderKind| {
        let holders = l.held.entry(token.to_string()).or_default();
        let h = LeaseHolder::new(slice, kind);
        if !holders.contains(&h) {
            holders.push(h);
        }
    };
    for s in i.slices.iter().filter(|s| building_on_lane(s)) {
        for t in l.touches.get(&s.id.raw).into_iter().flatten() {
            hold(t, &s.id.raw, HolderKind::Lane);
        }
    }
    // Every lease an exam at the integration head names, with those the exams name at the head the job measures:
    // a running proof job's when its selection is not the due one (the integration head or its lane moved since).
    let every: BTreeSet<String> = i
        .proof
        .exams
        .values()
        .flat_map(|e| e.items.values())
        .filter_map(|item| item.lease.and_then(lease_token))
        .map(str::to_string)
        .collect();
    for rec in i.evidence.steps.iter().filter(|s| under_way(s)) {
        let Some(slice) = rec.slice.as_deref().filter(|s| !s.is_empty()) else {
            // The night job under way: its runs' leases while its window's selection is the one it measures, else
            // every lease an exam names here and at the head it measures (erring toward busy), and always quiet.
            if crate::proof::night_under_way(rec) {
                let pair = rec.proof.as_ref();
                let known = pair
                    .filter(|p| p.integration == i.proof.integration && !i.proof.night.selection.is_empty())
                    .map(|_| night_takes(&i.proof.night.selection));
                let taken = known.unwrap_or_else(|| {
                    let at = pair.and_then(|p| i.proof.leases_at.get(&p.integration));
                    let mut t: BTreeSet<String> = every.iter().chain(at.into_iter().flatten()).cloned().collect();
                    t.insert(MACHINE_QUIET.to_string());
                    t
                });
                for t in &taken {
                    hold(t, "", HolderKind::Night);
                }
            }
            continue;
        };
        match rec.kind {
            StepKind::Fix => {
                for t in l.touches.get(slice).into_iter().flatten() {
                    hold(t, slice, HolderKind::Fix);
                }
            }
            StepKind::Proof => {
                // The selection the job was started from: the slice still due at the pair its record measures.
                let pair = rec.proof.as_ref();
                let known = pair.and_then(|pair| {
                    i.proof
                        .due
                        .get(slice)
                        .filter(|d| d.lane_head == pair.lane_head && i.proof.integration == pair.integration)
                        .map(|d| selection_leases(i.proof, &d.selection))
                });
                let taken = known.unwrap_or_else(|| {
                    let at = pair.and_then(|p| i.proof.leases_at.get(&p.integration));
                    every.iter().chain(at.into_iter().flatten()).cloned().collect()
                });
                for t in &taken {
                    hold(t, slice, HolderKind::Proof);
                }
            }
            _ => {}
        }
    }
    l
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
    use caster_contracts::config::ProjectConfig;
    use caster_contracts::flow::{Plan, PlannedSlice};
    use caster_contracts::ledger::{
        ActKind, CutEvent, Event, LaneReported, LaneStarted, LedgerLine, MergeRefused, OwnerAct, Provenance, Role,
        Source, TtyProvenance,
    };
    use caster_contracts::report::{Accepted, LaneReport};
    use caster_contracts::review::{Finding, Review};
    use caster_core::conventions::Conventions;
    use caster_core::ids::IdGrammar;
    use caster_io::gitx::{CommitInfo, RefInfo};
    use caster_op::{ConfigSource, fakes};
    use chrono::{DateTime, Duration, Utc};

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

        /// A done brief step of slice `id` that ended `minutes_ago`: the engine briefed it again (engine §3.2).
        fn rebriefed(&mut self, id: &str, minutes_ago: i64) -> &mut Self {
            let mut st = StepRecord::default();
            st.step = format!("brief-{id}-{minutes_ago}");
            st.kind = StepKind::Brief;
            st.slice = Some(id.into());
            st.state = StepState::Done;
            st.action = REBRIEF_WHY.into();
            st.ended_at = Some(Self::now() - Duration::minutes(minutes_ago));
            self.e.steps.push(st);
            self
        }

        fn owner(&mut self, kind: ActKind) -> &mut Self {
            let mut a = OwnerAct::default();
            a.act = kind;
            a.provenance = Some(Provenance::Tty(TtyProvenance::default()));
            self.event(5, Event::OwnerAct(a))
        }

        fn rank(&self, verdict: Verdict) -> Vec<NextAction> {
            self.rank_with(verdict, &crate::proof::ProofView::default())
        }

        /// The slices as the ranking derives them.
        fn slices(&self) -> Vec<SliceState> {
            self.view(Verdict::Go, &crate::proof::ProofView::default(), None, |i| {
                i.slices.to_vec()
            })
        }

        /// [`World::rank`] over `proof` as the proof view.
        fn rank_with(&self, verdict: Verdict, proof: &crate::proof::ProofView) -> Vec<NextAction> {
            self.view(verdict, proof, None, rank)
        }

        /// `f` over the ranking's inputs, with `proof` as the proof view and `leases` (else the leases they read).
        fn view<R>(
            &self,
            verdict: Verdict,
            proof: &crate::proof::ProofView,
            leases: Option<Leases>,
            f: impl FnOnce(&Inputs) -> R,
        ) -> R {
            let g = IdGrammar::from_cfg(&self.cfg.ids).unwrap();
            let c = Conventions::from_cfg(&self.cfg.commits, &g).unwrap();
            let mut e = self.e.clone();
            e.config = self.cfg.clone();
            let slices = derive_all(&e, &g, &c, Self::now());
            let root = self.dir.path().to_path_buf();
            let p = ProjectHandle::new(
                self.cfg.clone(),
                ConfigSource::MainRoot,
                root.clone(),
                root.clone(),
                root.join("ops"),
            );
            let held = crate::engine::held_specialists(&e.ledger);
            let stopped = crate::engine::stopped_specialists(&self.cfg, &held, &[]);
            let mut i = Inputs {
                project: &p,
                evidence: &e,
                slices: &slices,
                questions: &[],
                waiting: &[],
                verdict,
                stopped: &stopped,
                proof,
                leases: &Leases::default(),
            };
            let l = leases.unwrap_or_else(|| self::leases(&i));
            i.leases = &l;
            f(&i)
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

    /// SP18.f: `status --full`'s due proofs and machine card, from one view. A due proof whose items take the display
    /// waits for the machine by day, and the card lists it once the engine queued it; under way, it is an engine step
    /// and neither; its specialist held by the owner (R-SPEC-05), it waits for the specialist, not for the machine,
    /// and the card leaves it off.
    #[test]
    fn due_proofs_and_the_machine_card_leave_out_a_stopped_specialist() {
        let mut w = World::new();
        let mut alpha = caster_contracts::config::SpecialistSection::default();
        alpha.slices = vec!["G1*".into()];
        w.cfg.specialists.insert("alpha".into(), alpha);
        let lane = "1".repeat(40);
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", &lane)
            .built("G1-S1", &lane);
        let mut proof = crate::proof::ProofView {
            integration: "a".repeat(40),
            ..Default::default()
        };
        proof.due.insert(
            "G1-S1".into(),
            crate::proof::Due {
                lane_head: lane.clone(),
                ..Default::default()
            },
        );
        let mut queued = caster_contracts::engine::MachineWait::default();
        queued.slice = "G1-S1".into();
        queued.lane_head = lane.clone();
        queued.integration = proof.integration.clone();
        queued.since = Some(World::now());
        proof.machine.queue = vec![queued];
        let display: BTreeSet<String> = [crate::MACHINE_DISPLAY.to_string()].into();
        let mut l = Leases::default();
        l.proofs.insert("G1-S1".into(), display.clone());
        l.machine.insert("G1-S1".into(), display);
        let look = |w: &World| {
            w.view(Verdict::Go, &proof, Some(l.clone()), |i| {
                (due_proofs(i), machine(i).map(|c| c.jobs.len()))
            })
        };
        let due = |machine: bool, stopped: bool| {
            let mut d = DueProof::default();
            d.slice = Some("G1-S1".into());
            d.machine = machine;
            d.stopped = stopped;
            d
        };
        assert_eq!(look(&w), (vec![due(true, false)], Some(1)));
        // Under way: an engine step, not a due proof, and not on the card.
        let mut step = StepRecord::default();
        step.step = "20261101-0001-proof-G1-S1".into();
        step.kind = StepKind::Proof;
        step.slice = Some("G1-S1".into());
        step.state = StepState::Running;
        w.e.steps.push(step);
        let mut running = l.clone();
        running.machine.clear();
        assert_eq!(
            w.view(Verdict::Go, &proof, Some(running), |i| (due_proofs(i), machine(i))),
            (vec![], None)
        );
        w.e.steps.clear();
        // Held by the owner: it waits for alpha, and no act would let it go.
        let mut hold = OwnerAct::default();
        hold.act = ActKind::Hold;
        hold.specialist = Some("alpha".into());
        hold.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        w.event(1, Event::OwnerAct(hold));
        assert_eq!(look(&w), (vec![due(false, true)], None));
    }

    #[test]
    fn night_cards_keep_the_owner_request_to_plain_words() {
        let w = World::new();
        let head = "c".repeat(40);
        let mut proof = crate::proof::ProofView {
            integration: head.clone(),
            ..Default::default()
        };
        // A failed night receipt: one card, its request in plain words whatever a ledger line names.
        proof.night.failed = Some(crate::proof::NightFailure {
            head: head.clone(),
            failing: vec!["alpha.soak: fail".into()],
            passed_at: Some("a".repeat(40)),
            merges: vec!["G1-S1".into(), "$(touch x)\"`y`".into()],
            others: 2,
            error: String::new(),
        });
        let actions = w.rank_with(Verdict::Go, &proof);
        let cards: Vec<&NextAction> = actions
            .iter()
            .filter(|a| a.why.starts_with("the night job failed"))
            .collect();
        assert_eq!(cards.len(), 1, "{actions:#?}");
        assert_eq!(cards[0].kind, ActionKind::AskOwner);
        assert!(
            cards[0].why.starts_with(
                "the night job failed at ccccccc (alpha.soak: fail); merges since the last pass at aaaaaaa: G1-S1, \
                 ?(touch x)??y? and 2 other commits"
            ),
            "{}",
            cards[0].why
        );
        let cmd = cards[0].do_.cmd.as_deref().unwrap_or_default();
        assert!(
            cmd.starts_with("caster request head \"The night job failed at cccccccc"),
            "{cmd}"
        );
        assert_eq!(cmd.matches('"').count(), 2, "{cmd}");
        assert!(!cmd.contains('$') && !cmd.contains('`'), "{cmd}");
        // A window that does not read, while the exams name a quiet item: a card that names the items.
        let exam = caster_formats::exam::parse(
            "[items.\"alpha.soak\"]\nkind = \"producer\"\ntier = \"simulation\"\n\
             instrument = \"tools/proof/soak.sh\"\nlease = \"quiet\"\n\n[nightly]\nitems = [\"alpha.soak\"]\n",
        )
        .unwrap();
        let selection = crate::proof::select_nightly(&BTreeMap::from([("alpha".to_string(), exam.clone())]));
        proof.exams.insert("alpha".into(), exam);
        proof.night.failed = None;
        proof.night.problem = crate::proof::NightWindow::parse("late").unwrap_err();
        proof.night.selection = selection;
        let actions = w.rank_with(Verdict::Go, &proof);
        let card = actions
            .iter()
            .find(|a| a.why.contains("never run until the owner fixes it"))
            .expect("the window's card");
        assert!(
            card.why
                .starts_with("[proof] night = \"late\" does not read: write HH:MM-HH:MM in local time, or \"\""),
            "{}",
            card.why
        );
        assert!(card.why.contains("(alpha.soak)"), "{}", card.why);
        assert_eq!(card.do_.cmd.as_deref(), Some("caster config get proof.night"));
        // Due: the night job's proof action names no slice and says what it runs, where and in which window.
        proof.night.problem.clear();
        proof.night.window = "01:00-07:00".into();
        proof.night.opened = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).and_then(|d| d.and_hms_opt(1, 0, 0));
        proof.night.due = true;
        let actions = w.rank_with(Verdict::Go, &proof);
        let night: Vec<&NextAction> = actions.iter().filter(|a| a.kind == ActionKind::Proof).collect();
        assert_eq!(night.len(), 1, "{actions:#?}");
        assert_eq!(night[0].id, None);
        assert_eq!(
            night[0].why,
            "the night job: 1 quiet run at ccccccc in the night window 01:00-07:00 opened 2026-12-05 01:00; none \
             recorded yet"
        );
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
        assert_eq!(a[1].do_.cmd.as_deref(), Some("caster merge stage G1-S1"));
        assert_eq!(a[5].do_.tool.as_deref(), Some("lane_plan"));
    }

    #[test]
    fn next_offers_a_merge_as_its_merge_command() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa")
            .built("G1-S1", "1111111aaaa");
        w.review("G1-S1", "1111111aaaa", 0);
        let a = w.rank(Verdict::Go);
        assert_eq!(a[0].do_.cmd.as_deref(), Some("caster merge stage G1-S1"));
        assert_eq!(a[0].do_.agent, None);
        assert_eq!(a[0].do_.prompt, None);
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

    /// Briefs rank by how long they have waited, since their plan commit or their last dependency's merge, then by ID.
    /// In ID order alone a track that sorts late waited behind every other track's briefs for as long as those kept
    /// coming (acceptance pass 9: SUM0-S1, planned with the first hire and depending on nothing, never started while
    /// three other fronts worked).
    #[test]
    fn next_ranks_the_brief_that_waited_longest_first() {
        let mut w = World::new();
        for id in ["G1-S1", "G1-S2", "H1-S1", "Y2-S1", "Z9-S1", "Z9-S2", "Z9-S3"] {
            w.plan(id, &[], "");
        }
        let p = w.e.plan.as_mut().unwrap();
        for (id, deps) in [("G1-S2", vec!["Y2-S1", "G1-S1"]), ("Z9-S3", vec!["Z9-S1"])] {
            let s = p.slice.iter_mut().find(|s| s.id == id).unwrap();
            s.depends = deps.into_iter().map(str::to_string).collect();
        }
        // Newest first, as the integration branch's log reads.
        let commit = |minutes: i64, sha: &str, subject: &str, planned: &[&str]| {
            let mut c = CommitInfo::default();
            c.sha = sha.into();
            c.subject = subject.into();
            c.when = Some(World::now() - Duration::minutes(minutes));
            c.trailers = planned
                .iter()
                .map(|id| ("Caster-Plan".to_string(), id.to_string()))
                .collect();
            c
        };
        w.e.commits = vec![
            commit(5, &"a".repeat(40), "Plan H1: plan H1-S1 again", &["H1-S1"]),
            commit(10, &"b".repeat(40), "G1-S1 merged (claude 1111111): slice G1-S1", &[]),
            commit(40, &"c".repeat(40), "Plan H1: plan H1-S1", &["H1-S1"]),
            commit(50, &"d".repeat(40), "Plan G1: plan G1-S1, G1-S2", &["G1-S1", "G1-S2"]),
            commit(55, &"f".repeat(40), "Y2-S1 merged (claude 2222222): slice Y2-S1", &[]),
            commit(
                60,
                &"e".repeat(40),
                "Plan Z9: plan Z9-S1, Z9-S2, Z9-S3",
                &["Z9-S1", "Z9-S2", "Z9-S3"],
            ),
        ];
        let briefs = |w: &World| -> Vec<String> {
            w.rank(Verdict::Go)
                .into_iter()
                .filter(|a| a.kind == ActionKind::Brief)
                .filter_map(|a| a.id)
                .collect()
        };
        // Z9's two have waited 60 minutes (in ID order), H1-S1 40 (since its first plan commit), G1-S2 since the later
        // of its dependencies merged, 10 minutes ago; Z9-S3 waits for Z9-S1.
        assert_eq!(briefs(&w), ["Z9-S1", "Z9-S2", "H1-S1", "G1-S2"]);
        // A slice no plan commit names and that depends on nothing: its wait is not known, so it does not wait more.
        w.plan("M5-S1", &[], "");
        assert_eq!(briefs(&w), ["M5-S1", "Z9-S1", "Z9-S2", "H1-S1", "G1-S2"]);
    }

    #[test]
    fn next_rejected_slice_gets_one_owner_card_naming_its_report() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "").brief("G1-S1").lane("G1-S1", "1111111aaaa");
        w.plan("G1-S2", &[], "").brief("G1-S2");
        let reject = |w: &mut World, deviations: &[&str], open: &[&str]| {
            let mut report = LaneReport::default();
            report.sha = "1111111aaaa".into();
            report.accepted = Accepted::No;
            report.deviations = deviations.iter().map(|d| d.to_string()).collect();
            report.open = open.iter().map(|o| o.to_string()).collect();
            let mut r = LaneReported::default();
            r.id = "G1-S1".into();
            r.report = report;
            w.event(20, Event::LaneReported(r));
        };
        // G1-S2 waits on G1-S1, which never merges: only the owner's card ranks, for G1-S1 alone.
        {
            let p = w.e.plan.as_mut().unwrap();
            p.slice.iter_mut().find(|s| s.id == "G1-S2").unwrap().depends = vec!["G1-S1".into()];
        }
        // The card is for a rejection after the one re-brief a slice gets (engine §3.2): an earlier lane rejected
        // it, and a brief step briefed it again before the report below.
        let mut first = LaneReport::default();
        first.accepted = Accepted::No;
        let mut r = LaneReported::default();
        r.id = "G1-S1".into();
        r.report = first;
        w.event(40, Event::LaneReported(r));
        w.rebriefed("G1-S1", 30);
        reject(
            &mut w,
            &[" ", "the parser\tskips\nblank lines \u{1b}[31m"],
            &["an open item"],
        );
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::AskOwner, "G1-S1".to_string())]);
        assert_eq!(
            a[0].why,
            "G1-S1 is rejected: its lane report at 1111111 reads `Accepted: no` (first deviation: \"the parser skips \
             blank lines ?[31m\"); no diagnosis is planned, and no step builds, reviews or merges it"
        );
        assert_eq!(a[0].do_.cmd.as_deref(), Some("caster slice show G1-S1"));
        assert_eq!((a[0].do_.agent.as_deref(), a[0].do_.tool.as_deref()), (None, None));
        assert_eq!(a[0].rank, 1);
        // With no deviation, the first open item; with neither, it says so.
        reject(&mut w, &[], &["", "the lexer is not done"]);
        let a = w.rank(Verdict::Go);
        assert!(
            a[0].why.contains("(first open item: \"the lexer is not done\")"),
            "{}",
            a[0].why
        );
        reject(&mut w, &[], &[]);
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::AskOwner, "G1-S1".to_string())]);
        assert!(
            a[0].why.contains("(it gives no deviation or open item)"),
            "{}",
            a[0].why
        );
        // A diagnosis slice planned for it leaves the card out (it waits on G1-S1 too, so nothing ranks).
        w.plan("G1-S3", &[], "");
        {
            let p = w.e.plan.as_mut().unwrap();
            let s = p.slice.iter_mut().find(|s| s.id == "G1-S3").unwrap();
            s.title = "Diagnose the parser".into();
            s.depends = vec!["G1-S1".into()];
        }
        let a = w.rank(Verdict::Go);
        assert!(a.is_empty(), "{:?}", kinds(&a));
    }

    /// A slice its own lane rejects goes back to the brief step once (engine §3.2): a brief action, no owner card;
    /// once the brief step is done (it removed the lane), the rejected report no longer counts and the slice launches
    /// again; its next rejection is the owner's card. A reviewed slice is the owner's at once.
    #[test]
    fn next_a_slice_its_lane_rejects_is_briefed_again_once() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "").brief("G1-S1").lane("G1-S1", "1111111aaaa");
        let reject = |w: &mut World, minutes_ago: i64| {
            let mut report = LaneReport::default();
            report.sha = "1111111aaaa".into();
            report.accepted = Accepted::No;
            report.deviations = vec!["stopped under the brief's stop rule (dossier lacks a needed source)".into()];
            let mut r = LaneReported::default();
            r.id = "G1-S1".into();
            r.report = report;
            w.event(minutes_ago, Event::LaneReported(r));
        };
        reject(&mut w, 40);
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::Brief, "G1-S1".to_string())]);
        assert_eq!(a[0].why, REBRIEF_WHY);
        assert_eq!(a[0].do_.agent.as_deref(), Some("caster:brief-writer"));
        // A hold that blocks the brief writer: the owner's card instead, as before.
        let mut held = World::new();
        held.plan("G1-S1", &[], "").brief("G1-S1").lane("G1-S1", "1111111aaaa");
        reject(&mut held, 40);
        held.cfg.owner.hold_blocks = vec!["brief-writer".into()];
        held.owner(ActKind::Hold);
        assert!(
            held.rank(Verdict::Go)
                .iter()
                .any(|x| x.kind == ActionKind::AskOwner && x.id.as_deref() == Some("G1-S1")),
            "the rejected slice's card"
        );
        // The brief step briefed it again and removed the lane: the slice is briefed, not rejected, and launches.
        w.rebriefed("G1-S1", 30);
        w.e.refs.clear();
        w.e.lane_commits.clear();
        let slices = w.slices();
        let s = slices.iter().find(|s| s.id.raw == "G1-S1").unwrap();
        assert_eq!(s.row.stage, Stage::Briefed);
        assert!(!s.row.flags.contains(&Flag::Rejected), "{:?}", s.row.flags);
        assert!(s.facts.rebriefed && s.facts.report.is_none());
        assert_eq!(kinds(&w.rank(Verdict::Go)), [(ActionKind::Launch, "G1-S1".to_string())]);
        // Its new lane rejects it too: the owner's card, no second re-brief.
        w.lane("G1-S1", "2222222bbbb");
        reject(&mut w, 10);
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::AskOwner, "G1-S1".to_string())]);
        assert!(a[0].why.starts_with("G1-S1 is rejected"), "{}", a[0].why);
        // The re-brief's brief step failed twice since the report: the owner's card again.
        let mut failing = World::new();
        failing
            .plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        reject(&mut failing, 40);
        for n in [30, 20] {
            failing.rebriefed("G1-S1", n);
            failing.e.steps.last_mut().unwrap().state = StepState::Failed;
        }
        assert_eq!(
            kinds(&failing.rank(Verdict::Go)),
            [(ActionKind::AskOwner, "G1-S1".to_string())]
        );
        // A lane started after the report (by hand) is not the rejected one: nothing briefs it again.
        let mut restarted = World::new();
        restarted
            .plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        reject(&mut restarted, 40);
        let mut st = LaneStarted::default();
        st.id = Some("G1-S1".into());
        st.agent_id = "a2".into();
        restarted.event(10, Event::LaneStarted(st));
        assert!(
            !restarted.rank(Verdict::Go).iter().any(|x| x.kind == ActionKind::Brief),
            "no re-brief over a lane started since"
        );
        // A re-brief with no time is spent all the same, and supersedes nothing: the owner's card.
        let mut timeless = World::new();
        timeless
            .plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        reject(&mut timeless, 40);
        timeless.rebriefed("G1-S1", 30);
        timeless.e.steps.last_mut().unwrap().ended_at = None;
        assert_eq!(
            kinds(&timeless.rank(Verdict::Go)),
            [(ActionKind::AskOwner, "G1-S1".to_string())]
        );
        // A slice rejected after its review is the owner's at once.
        let mut reviewed = World::new();
        reviewed
            .plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        reviewed.review("G1-S1", "1111111aaaa", 0);
        reject(&mut reviewed, 40);
        assert_eq!(
            kinds(&reviewed.rank(Verdict::Go)),
            [(ActionKind::AskOwner, "G1-S1".to_string())]
        );
    }

    /// A merge refused for protected paths at the lane head (`owner state`'s card) is no merge until the owner's
    /// Allow covers it: `merge stage` would refuse it again, and the engine counts the refusal repeated as a failed
    /// try (acceptance pass 8: HQ0-S2 refused again before the Allow, left to the owner, never merged). An owner card
    /// names it instead. A lane that moved past the refused commit is judged again.
    #[test]
    fn next_holds_a_merge_whose_protected_refusal_waits_for_the_allow() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa")
            .built("G1-S1", "1111111aaaa");
        w.review("G1-S1", "1111111aaaa", 0);
        let merge = [(ActionKind::Merge, "G1-S1".to_string())];
        assert_eq!(kinds(&w.rank(Verdict::Go)), merge);
        let refuse = |w: &mut World, minutes: i64, code: &str, sha: &str| {
            let mut r = MergeRefused::default();
            r.id = "G1-S1".into();
            r.code = code.into();
            r.paths = vec!["docs/guard.md".into()];
            r.sha = sha.into();
            w.event(minutes, Event::MergeRefused(r));
        };
        // Another refusal (a ratchet's) holds nothing here: its own card and the engine's tries say it.
        refuse(&mut w, 12, "RATCHET", "1111111aaaa");
        assert_eq!(kinds(&w.rank(Verdict::Go)), merge);
        refuse(&mut w, 10, "PROTECTED_PATH_TOUCHED", "1111111aaaa");
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::AskOwner, "G1-S1".to_string())]);
        assert_eq!(
            a[0].why,
            "merge refused at 1111111 for protected paths (docs/guard.md): it waits for the owner's allow-protected \
             bound to that commit, and no merge runs until then"
        );
        assert_eq!(a[0].do_.cmd.as_deref(), Some("caster merge plan G1-S1"));
        // The owner's Allow covers it: the merge ranks again.
        let mut act = OwnerAct::default();
        act.act = ActKind::AllowProtected;
        act.id = Some("G1-S1".into());
        act.paths = vec!["docs/guard.md".into()];
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        w.event(8, Event::OwnerAct(act));
        assert_eq!(kinds(&w.rank(Verdict::Go)), merge);
        // A new refusal of the same commit waits again; once the lane moves past it, the new head is judged.
        refuse(&mut w, 6, "PROTECTED_PATH_TOUCHED", "1111111aaaa");
        assert_eq!(of(&w.rank(Verdict::Go), "G1-S1"), [ActionKind::AskOwner]);
        w.lane("G1-S1", "2222222bbbb").built("G1-S1", "2222222bbbb");
        w.review("G1-S1", "2222222bbbb", 0);
        assert_eq!(kinds(&w.rank(Verdict::Go)), merge);
        // A refusal recorded without its commit (an older ledger) holds nothing.
        refuse(&mut w, 2, "PROTECTED_PATH_TOUCHED", "");
        assert_eq!(kinds(&w.rank(Verdict::Go)), merge);
    }

    /// A slice that rebaselines items and whose merge was refused for protected paths at its lane head waits for two
    /// owner acts: `next` shows both cards, the Allow first (the merge judges protected paths before the proof), then
    /// the rebaseline's, whether its items ran in no proof job (nothing to accept) or their candidates wait for the
    /// accept. Neither card hides the other, and no merge ranks.
    #[test]
    fn next_shows_the_allow_and_rebaseline_cards_of_a_merge_waiting_for_both() {
        let mut w = World::new();
        let lane = "1111111aaaa";
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", lane)
            .built("G1-S1", lane);
        w.review("G1-S1", lane, 0);
        w.e.plan.as_mut().unwrap().slice[0].rebaseline = vec!["alpha.check".into()];
        let refuse = |w: &mut World, minutes: i64, code: &str| {
            let mut r = MergeRefused::default();
            r.id = "G1-S1".into();
            r.code = code.into();
            r.paths = vec!["specialists/alpha/proof/golden.txt".into()];
            r.sha = lane.into();
            w.event(minutes, Event::MergeRefused(r));
        };
        let cards = |w: &World| -> Vec<(ActionKind, String, String)> {
            w.rank(Verdict::Go)
                .into_iter()
                .map(|a| (a.kind, a.why, a.do_.cmd.unwrap_or_default()))
                .collect()
        };
        let allow = (
            ActionKind::AskOwner,
            "merge refused at 1111111 for protected paths (specialists/alpha/proof/golden.txt): it waits for the \
             owner's allow-protected bound to that commit, and no merge runs until then"
                .to_string(),
            "caster merge plan G1-S1".to_string(),
        );
        // No receipt holds the item: nothing to accept. The protected refusal adds the Allow's card before it.
        refuse(&mut w, 15, "PROTECTED_PATH_TOUCHED");
        let unrun = cards(&w);
        assert_eq!(unrun.len(), 2, "{unrun:#?}");
        assert_eq!(unrun[0], allow);
        assert!(
            unrun[1]
                .1
                .starts_with("rebaselines alpha.check, which ran in no proof job"),
            "{unrun:#?}"
        );
        assert_eq!(unrun[1].2, "caster merge plan G1-S1");
        // A receipt ran the item and the merge refused its candidates: the accept's card follows the Allow's.
        let mut r = caster_contracts::proof::Receipt::default();
        r.id = "G1-S1".into();
        r.step = "20260101-0001-proof-G1-S1".into();
        r.lane_head = lane.into();
        r.label = caster_contracts::proof::ReceiptLabel::Passed;
        let mut item = caster_contracts::proof::ReceiptItem::default();
        item.item = "alpha.check".into();
        item.result = caster_contracts::proof::ItemResult::Pass;
        r.items = vec![item];
        let mut step = StepRecord::default();
        step.step = r.step.clone();
        step.kind = StepKind::Proof;
        step.state = StepState::Done;
        step.slice = Some("G1-S1".into());
        let mut pair = caster_contracts::engine::StepProof::default();
        pair.lane_head = lane.into();
        pair.receipt = caster_io::receipts::receipt_digest(&r);
        step.proof = Some(pair);
        w.event(14, Event::ProofRan(r));
        w.e.receipts = crate::proof::Receipts::index(&w.e.ledger, &[step]);
        refuse(&mut w, 13, "REBASELINE_PENDING");
        let pending = cards(&w);
        assert_eq!(pending.len(), 2, "{pending:#?}");
        assert_eq!(pending[0], allow);
        assert!(
            pending[1].1.starts_with(
                "rebaselines alpha.check: the candidate goldens its proof kept at 1111111a wait for your accept"
            ),
            "{pending:#?}"
        );
        assert_eq!(pending[1].2, "caster baseline accept G1-S1 1111111a");
    }

    /// An instrument path is lifted only by an Allow bound to the refused commit, as the merge reads it: an Allow
    /// without the commit leaves the merge held (and the card), the bound one lets it rank.
    #[test]
    fn next_holds_an_instrument_merge_until_the_allow_bound_to_its_commit() {
        let mut w = World::new();
        w.cfg.proof.instrument_paths = vec!["tools/proof/**".into()];
        w.plan("G1-S1", &[], "")
            .brief("G1-S1")
            .lane("G1-S1", "3333333cccc")
            .built("G1-S1", "3333333cccc");
        w.review("G1-S1", "3333333cccc", 0);
        let mut r = MergeRefused::default();
        r.id = "G1-S1".into();
        r.code = "PROTECTED_PATH_TOUCHED".into();
        r.paths = vec!["tools/proof/compare.py".into()];
        r.sha = "3333333cccc".into();
        w.event(10, Event::MergeRefused(r));
        let card = [(ActionKind::AskOwner, "G1-S1".to_string())];
        assert_eq!(kinds(&w.rank(Verdict::Go)), card);
        let allow = |w: &mut World, minutes: i64, sha: Option<&str>| {
            let mut act = OwnerAct::default();
            act.act = ActKind::AllowProtected;
            act.id = Some("G1-S1".into());
            act.paths = vec!["tools/proof/compare.py".into()];
            act.sha = sha.map(str::to_string);
            act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
            w.event(minutes, Event::OwnerAct(act));
        };
        allow(&mut w, 8, None);
        assert_eq!(
            kinds(&w.rank(Verdict::Go)),
            card,
            "an Allow bound to no commit lifts no instrument path"
        );
        allow(&mut w, 6, Some("3333333cccc"));
        assert_eq!(kinds(&w.rank(Verdict::Go)), [(ActionKind::Merge, "G1-S1".to_string())]);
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
    fn next_budget_slow_notes_it_and_hold_launches_none() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "").brief("G1-S1");
        let go = w.rank(Verdict::Go);
        assert_eq!(kinds(&go), [(ActionKind::Launch, "G1-S1".to_string())]);
        let slow = w.rank(Verdict::Slow);
        assert_eq!(kinds(&slow), [(ActionKind::Launch, "G1-S1".to_string())]);
        assert!(slow[0].why.contains("budget slow"), "{}", slow[0].why);
        let hold = w.rank(Verdict::Hold);
        assert!(hold.is_empty());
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
    fn next_launches_a_lane_for_a_slice_planned_for_a_removed_executor() {
        let mut w = World::new();
        w.plan("G1-S1", &[], "kimi").brief("G1-S1");
        let a = w.rank(Verdict::Go);
        assert_eq!(kinds(&a), [(ActionKind::Launch, "G1-S1".to_string())]);
        assert_eq!(a[0].do_.agent.as_deref(), Some("caster:lane"));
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
        // A machine lease token overlaps only itself, never a path or a glob (specialists §8).
        assert!(overlaps(&v(&[MACHINE_DISPLAY]), &v(&["docs/a.md", MACHINE_DISPLAY])));
        assert!(!overlaps(&v(&[MACHINE_DISPLAY]), &v(&[MACHINE_QUIET])));
        assert!(!overlaps(&v(&[MACHINE_DISPLAY]), &v(&["**"])));
        assert!(!overlaps(&v(&["**/*.rs"]), &v(&[MACHINE_QUIET])));
    }

    #[test]
    fn next_display_lane_holds_back_a_display_launch_only() {
        let mut w = World::new();
        w.plan("G1-S1", &["src/a/**", MACHINE_DISPLAY], "")
            .brief("G1-S1")
            .lane("G1-S1", "1111111aaaa");
        w.plan("G1-S2", &["docs/b.md", MACHINE_DISPLAY], "").brief("G1-S2");
        w.plan("G1-S3", &["docs/c.md", MACHINE_QUIET], "").brief("G1-S3");
        let a = w.rank(Verdict::Go);
        assert!(of(&a, "G1-S2").is_empty(), "the building G1-S1 holds the display");
        assert_eq!(of(&a, "G1-S3"), [ActionKind::Launch], "the quiet lease is free");
    }

    #[test]
    fn state_unknown_machine_tokens_are_named() {
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(unknown_tokens(&v(&[MACHINE_DISPLAY, " @machine/quiet ", "src/**"])).is_empty());
        assert_eq!(
            unknown_tokens(&v(&["@machine/gpu", "@", "@machine/display/x", "src/@a"])),
            ["@machine/gpu", "@", "@machine/display/x"]
        );
        assert_eq!(lease_token(ExamLease::Display), Some(MACHINE_DISPLAY));
        assert_eq!(lease_token(ExamLease::Quiet), Some(MACHINE_QUIET));
    }
}
