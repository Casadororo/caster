//! The snapshot and the StatusCard (architecture §6.4, §14): computed from the evidence, cached in
//! `<ops>/snapshot.json` keyed by the state stamp (the git stamp and the ops files) with its `at` time, and the
//! card's fact-only text copy (no `do` payload, no imperative sentence, 1,500 characters or fewer).

use crate::derive::derive_all;
use crate::economy::{self, QuotaMode};
use crate::evidence::{Readers, gather_with, state_key};
use crate::next::{self, Inputs};
use crate::paths::{git_env, integration_dir, project_path};
use crate::{Detail, Evidence, SliceState};
use caster_contracts::economy::Budget;
use caster_contracts::owner::Question;
use caster_contracts::state::{
    ActionKind, BudgetSummary, Flag, NextAction, ReadySets, RunKind, RunningItem, Stage, StatusCard, StatusSnapshot,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::Conventions;
use caster_core::ids::{IdGrammar, Ids};
use caster_io::gitx::{Git, Stamp};
use caster_op::{Ctx, ProjectHandle};
use chrono::Duration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The most characters of the card's text copy (architecture §6.4, R-CTX-01).
pub const CARD_TEXT_MAX: usize = 1500;
/// The most IDs a ready set, running list or warning list of the card holds.
const CARD_LIST_MAX: usize = 6;
/// The most `next` actions the card carries.
const CARD_NEXT_MAX: usize = 3;
/// The snapshot cache file in the ops dir.
pub(crate) const SNAPSHOT_FILE: &str = "snapshot.json";

/// Everything one computation produced.
pub(crate) struct Computed {
    pub budget: Budget,
    pub actions: Vec<NextAction>,
    pub snapshot: StatusSnapshot,
    /// When the owner last made `ask release` (engine §7).
    pub released_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The slices whose review has findings decided `fix` and no fix by the engine yet (E3).
    pub to_fix: Vec<String>,
    /// Whether the plan has no slice and no slice is known otherwise (E3: the engine plans).
    pub plan_empty: bool,
    /// Whether a plan step's slices wait in `@ops/engine/plan.json` (E3).
    pub plan_pending: bool,
    /// The quote of the request whose plan waits in `@ops/engine/plan.json` (specialists §5.1).
    pub quote: Option<caster_core::owner::Quote>,
    /// The requests intake may take in now, oldest first, as `R<n>` (specialists §5.1 `requests_open`).
    pub requests_open: Vec<String>,
    /// The specialists the owner holds one by one (R-SPEC-05).
    pub held: Vec<caster_contracts::state::HeldSpecialist>,
    /// The specialists that start nothing, with their lines ([`crate::engine::stopped_specialists`]), the engine's
    /// pauses read from `state.json`.
    pub stopped: std::collections::BTreeMap<String, String>,
    /// The proof's view: the integration head's exams and the slices whose proof is due (specialists §7.3).
    pub proof: crate::proof::ProofView,
    /// The slices their proof blocks (specialists §5.4), each with whether its owner card is raised.
    pub blocked: Vec<crate::proof::Blocked>,
    /// The machine leases (specialists §8, [`next::Leases`]).
    pub leases: next::Leases,
}

/// The grammar and conventions of a project.
pub(crate) fn grammar(p: &ProjectHandle) -> Result<(IdGrammar, Conventions), CasterError> {
    let c = Conventions::from_project(&p.config)?;
    Ok((c.grammar().clone(), c))
}

/// The open and answered questions of `paths.questions`; a missing file has none.
pub(crate) fn questions(p: &ProjectHandle) -> Vec<Question> {
    let path = project_path(p, &p.config.paths.questions);
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let loc = caster_core::locale::resolve(&p.config);
    let mut qs = caster_formats::questions::parse(&text, &loc);
    qs.sort_by_key(|q| q.n);
    qs
}

/// Gathers, derives and ranks: the whole state at this moment.
pub(crate) fn compute(ctx: &Ctx, readers: &mut Readers, quotas: QuotaMode) -> Result<Computed, CasterError> {
    let p = ctx.project()?;
    let now = ctx.now();
    let (g, c) = grammar(p)?;
    // The engine's pending plan before the ledger: intake appends its outcome line before it writes the plan, so a
    // plan read here has its line in the ledger read next, and its quote is never missed.
    let pending = crate::engine::read_plan(&p.ops_dir);
    let e = gather_with(ctx, readers)?;
    let slices = derive_all(&e, &g, &c, now);
    let usage = economy::usages(ctx, quotas);
    let budget = economy::budget_of(ctx, &usage, &e.ledger, false);
    let questions = questions(p);
    let waiting: Vec<caster_contracts::engine::StepRecord> = e
        .steps
        .iter()
        .filter(|s| s.state == caster_contracts::engine::StepState::WaitingOwner)
        .cloned()
        .collect();
    // The engine's state: its machine queue (a debt job queued there has the integration head read, for its card)
    // and its pauses.
    let state_path = crate::engine::state_path(&p.ops_dir);
    let state = crate::engine::read_state(&p.ops_dir);
    let debt_queued = state
        .as_ref()
        .is_some_and(|s| s.machine.iter().any(|w| crate::proof::debt_of(&w.slice).is_some()));
    // The receipts that count, indexed once per evidence read, and the proofs due (specialists §7.3); the slices
    // their proof blocks (§5.4).
    let mut proof = crate::proof::view(ctx, &e, &slices, &e.receipts, debt_queued);
    proof.leases_at = crate::proof::leases_at(ctx, &e, &proof.integration);
    let blocked = crate::proof::blocks(&slices, &e.receipts, &e.ledger, &questions);
    // The specialists that start nothing (R-SPEC-05): the config's, the owner's and the engine's, in one place. A
    // `state.json` that is there but cannot be read stops every declared specialist, as the engine's start does when
    // it cannot read the owner's holds; the engine writes the file again at its next tick.
    let held = crate::engine::held_specialists(&e.ledger);
    // The machine (specialists §8): the jobs the engine queued for it, and the owner's newest act.
    proof.machine.at = crate::proof::machine_at(&e.ledger);
    proof.machine.queue = state.as_ref().map(|s| s.machine.clone()).unwrap_or_default();
    let stopped = match state {
        Some(state) => crate::engine::stopped_specialists(&p.config, &held, &state.paused_specialists),
        None if state_path.exists() => p
            .config
            .specialists
            .keys()
            .map(|id| {
                (
                    id.clone(),
                    format!("the engine's state could not be read: `{id}` waits"),
                )
            })
            .collect(),
        None => crate::engine::stopped_specialists(&p.config, &held, &[]),
    };
    let mut inputs = Inputs {
        project: p,
        evidence: &e,
        slices: &slices,
        questions: &questions,
        waiting: &waiting,
        verdict: budget.verdict,
        stopped: &stopped,
        proof: &proof,
        leases: &next::Leases::default(),
    };
    // The machine leases (specialists §8): one reading for the ranking and the engine's plan.
    let leases = next::leases(&inputs);
    inputs.leases = &leases;
    let actions = next::rank(&inputs);
    // The proofs due that have not started, and the jobs that wait for the owner's `machine` act (specialists §8):
    // what the app shows beside the engine's steps and on Needs you.
    let proofs = next::due_proofs(&inputs);
    let machine = next::machine(&inputs);
    let released_at = e
        .ledger
        .iter()
        .filter(|l| {
            matches!(&l.event, caster_contracts::ledger::Event::OwnerAct(a)
                if a.act == caster_contracts::ledger::ActKind::Release && a.provenance.is_some())
        })
        .map(|l| l.ts)
        .max();
    let quote = pending.as_ref().and_then(|plan| {
        caster_core::owner::plan_quote(
            &e.ledger,
            plan,
            p.config.owner.quote_hold_over,
            p.config.engine.max_agents,
        )
    });
    let mut card = build_card(ctx, p, &e, &g, &slices, &questions, &budget, &actions);
    if let Some(q) = quote.as_ref().filter(|q| q.held) {
        card.owner.quote_waiting = q.request.clone();
    }
    let mut snap = StatusSnapshot::default();
    snap.card = card;
    snap.slices = slices.iter().map(|s| s.row.clone()).collect();
    snap.lanes = e.lanes.clone();
    snap.sessions = e.sessions.clone();
    snap.questions = questions.clone();
    snap.usage = usage;
    snap.stamp = Some(state_key(ctx, &e.stamp));
    snap.errors = e.errors.clone();
    // The slices that wait on an unmerged dependency, in plan order ([`next::waiting`]).
    snap.waiting = next::waiting(&slices)
        .into_iter()
        .map(|(s, on)| {
            let mut w = crate::ops::Waiting::default();
            w.id = s.id.raw.clone();
            w.stage = s.row.stage;
            w.on = on.into_iter().map(str::to_string).collect();
            w
        })
        .collect();
    snap.proofs = proofs;
    snap.machine = machine;
    let to_fix = slices
        .iter()
        .filter(|s| s.facts.fix_items > 0 && s.facts.fixed_sha.is_none())
        .map(|s| s.id.raw.clone())
        .collect();
    let plan_empty = slices.is_empty() && e.plan.as_ref().is_none_or(|p| p.slice.is_empty());
    let requests_open = caster_core::owner::requests_open(&e.ledger, p.config.owner.request_grace_s, now)
        .into_iter()
        .filter_map(|a| a.request.as_deref().and_then(caster_core::owner::request_number))
        .map(caster_core::owner::request_id)
        .collect();
    Ok(Computed {
        budget,
        actions,
        snapshot: snap,
        released_at,
        to_fix,
        plan_empty,
        plan_pending: pending.is_some(),
        quote,
        requests_open,
        held,
        stopped,
        proof,
        blocked,
        leases,
    })
}

/// The StatusCard.
#[allow(clippy::too_many_arguments)]
fn build_card(
    ctx: &Ctx,
    p: &ProjectHandle,
    e: &Evidence,
    g: &IdGrammar,
    slices: &[SliceState],
    questions: &[Question],
    budget: &Budget,
    actions: &[NextAction],
) -> StatusCard {
    let now = ctx.now();
    let mut card = StatusCard::default();
    card.project = p.id.clone();
    // Whole seconds, as the card's documented shape shows them (§6.4).
    card.at = chrono::SubsecRound::trunc_subsecs(now, 0);
    card.integration = e.integration.clone();
    card.hold = caster_core::owner::hold_state(&e.ledger);

    // Running: slices building, then pending launches not yet started.
    let mut running: Vec<RunningItem> = Vec::new();
    for s in slices.iter().filter(|s| s.row.stage == Stage::Building) {
        let mut r = RunningItem::default();
        r.id = s.id.raw.clone();
        r.kind = s.facts.lane_kind.unwrap_or_default();
        r.agent_id = s.facts.agent_id.clone();
        let started = s.facts.started_at;
        r.age_min = started.map_or(0, |t| minutes(now - t));
        r.stalled = s.row.flags.contains(&Flag::Stalled);
        r.state = if s.row.flags.contains(&Flag::Cut) {
            "cut"
        } else if r.stalled {
            "stalled"
        } else {
            "working"
        }
        .to_string();
        running.push(r);
    }
    for l in e.lanes.iter().filter(|l| l.state == "pending") {
        let Some(id) = &l.id else { continue };
        if running.iter().any(|r| r.id == *id) {
            continue;
        }
        let mut r = RunningItem::default();
        r.id = id.clone();
        r.kind = match l.kind {
            caster_contracts::config::LaneKind::Workflow => RunKind::Workflow,
            _ => RunKind::Agent,
        };
        r.agent_id = l.agent_id.clone();
        r.age_min = l.started.map_or(0, |t| minutes(now - t));
        r.state = "pending".into();
        running.push(r);
    }
    running.truncate(CARD_LIST_MAX);
    card.running = running;

    // Ready sets.
    let mut ready = ReadySets::default();
    let ids_of = |pred: &dyn Fn(&NextAction) -> bool| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for a in actions.iter().filter(|a| pred(a)) {
            if let Some(id) = &a.id
                && !v.contains(id)
            {
                v.push(id.clone());
            }
        }
        v.truncate(CARD_LIST_MAX);
        v
    };
    ready.brief = ids_of(&|a| a.kind == ActionKind::Brief);
    ready.launch = ids_of(&|a| a.kind == ActionKind::Launch);
    ready.review = ids_of(&|a| a.kind == ActionKind::Review);
    ready.decide = ids_of(&|a| a.kind == ActionKind::Decide);
    ready.merge = ids_of(&|a| a.kind == ActionKind::Merge);
    ready.push = e.integration.ahead;
    card.ready = ready;

    // The owner.
    let open = u32::try_from(questions.iter().filter(|q| q.is_open()).count()).unwrap_or(u32::MAX);
    card.owner.open_questions = open;
    card.owner.gates_waiting = next::gates_waiting(p, e, slices);
    card.owner.gates_waiting.truncate(CARD_LIST_MAX);
    card.owner.protected_waiting = crate::owner::protected_requests(&p.config, &e.ledger)
        .into_iter()
        .map(|r| r.id)
        .collect();
    card.owner.protected_waiting.truncate(CARD_LIST_MAX);
    // Each is the engine's to take in; one whose intake is left to the owner, the engine's reason names.
    card.owner.open_requests = u32::try_from(caster_core::owner::open_requests(&e.ledger).len()).unwrap_or(u32::MAX);
    card.owner.needs_owner = open > 0
        || !card.owner.gates_waiting.is_empty()
        || !card.owner.protected_waiting.is_empty()
        || budget.verdict == caster_contracts::economy::Verdict::Hold
        // Every owner card of `next`: a question, a gate, or an exam at the integration head that holds work (SP14.c).
        || actions.iter().any(|a| a.kind == ActionKind::AskOwner)
        || slices
            .iter()
            .any(|s| s.row.flags.contains(&Flag::Rejected) && !s.row.flags.contains(&Flag::Diagnose));

    // The budget.
    let mut b = BudgetSummary::default();
    b.window_used_pct = budget.window_used_pct.map(|x| x.clamp(0.0, 1000.0).round() as u32);
    b.pace = budget.pace.as_ref().map(|x| x.label.clone()).unwrap_or_default();
    b.verdict = budget.verdict;
    b.resets_in_min = budget.resets_in_min;
    card.budget = b;

    card.engine = crate::engine::summary(p, &ctx.env, now);
    card.next = actions.iter().take(CARD_NEXT_MAX).cloned().collect();
    card.warnings = warnings(e, g, slices);
    card
}

/// The card's warnings: failed sources, worktrees of merged lanes, ID case collisions.
fn warnings(e: &Evidence, g: &IdGrammar, slices: &[SliceState]) -> Vec<String> {
    let mut w: Vec<String> = Vec::new();
    let merged_branches: BTreeSet<&str> = slices
        .iter()
        .filter(|s| s.row.stage >= Stage::Merged)
        .filter_map(|s| s.facts.lane_branch.as_deref())
        .collect();
    let stale = e
        .worktrees
        .iter()
        .filter(|wt| wt.branch.as_deref().is_some_and(|b| merged_branches.contains(b)))
        .count();
    if stale > 0 {
        let word = if stale == 1 { "worktree" } else { "worktrees" };
        w.push(format!("{stale} merged {word} not cleaned"));
    }
    if cfg!(any(windows, target_os = "macos")) {
        let mut ids = Ids::default();
        for s in slices {
            ids.insert(s.id.clone());
        }
        for (a, b) in ids.case_collisions(g) {
            w.push(format!("W_ID_CASE_COLLISION: {a} and {b} share a review key"));
        }
    }
    w.extend(e.errors.iter().cloned());
    w.truncate(CARD_LIST_MAX);
    w
}

/// Whole minutes, never negative.
fn minutes(d: Duration) -> u32 {
    u32::try_from(d.num_minutes().max(0)).unwrap_or(u32::MAX)
}

/// The snapshot cache: the snapshot with how much it holds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Cached {
    /// `full` or `card`.
    pub detail: String,
    #[serde(flatten)]
    pub snapshot: StatusSnapshot,
}

/// The state stamp of a project now, without gathering: the git stamp and the ops files.
pub(crate) fn current_key(ctx: &Ctx) -> Option<String> {
    let p = ctx.project().ok()?;
    let git = Git::open_with(&integration_dir(p), git_env(&ctx.env)).ok()?;
    let branch = p.config.git.integration_branch.as_str();
    let stamp = Stamp(Git::stamp(&git.watched(&[branch])).0);
    Some(state_key(ctx, &stamp))
}

/// The cached snapshot, when its stamp is current and it is younger than `orchestrator.snapshot_max_age_min`.
pub(crate) fn cached(ctx: &Ctx, detail: Detail) -> Option<StatusSnapshot> {
    let p = ctx.project().ok()?;
    let c: Cached = caster_io::opsfs::read_json(&p.ops_dir.join(SNAPSHOT_FILE))?;
    if detail == Detail::Full && c.detail != "full" {
        return None;
    }
    let max_age = Duration::minutes(i64::from(p.config.orchestrator.snapshot_max_age_min.max(1)));
    let age = ctx.now() - c.snapshot.card.at;
    if age < Duration::zero() || age > max_age {
        return None;
    }
    let key = current_key(ctx)?;
    (c.snapshot.stamp.as_deref() == Some(key.as_str())).then_some(c.snapshot)
}

/// Writes the snapshot cache (best effort: a cache that cannot be written changes no answer). `--plan` writes
/// nothing, not even this cache.
pub(crate) fn store(ctx: &Ctx, snap: &StatusSnapshot) {
    if ctx.plan_only() {
        return;
    }
    let Ok(p) = ctx.project() else { return };
    let c = Cached {
        detail: "full".into(),
        snapshot: snap.clone(),
    };
    let Ok(_lock) = caster_io::opsfs::lock(&p.ops_dir) else {
        return;
    };
    let _ = caster_io::opsfs::write_json(&p.ops_dir.join(SNAPSHOT_FILE), &c);
}

/// A snapshot trimmed to a detail.
pub(crate) fn trim(mut s: StatusSnapshot, detail: Detail) -> StatusSnapshot {
    if detail == Detail::Card {
        let card = std::mem::take(&mut s.card);
        let stamp = s.stamp.take();
        let errors = std::mem::take(&mut s.errors);
        s = StatusSnapshot::default();
        s.card = card;
        s.stamp = stamp;
        s.errors = errors;
    }
    s
}

/// The fact sentence a `next` action stands for, with no payload and no imperative.
pub fn action_fact(a: &NextAction) -> String {
    let id = a.id.as_deref().unwrap_or("");
    match a.kind {
        ActionKind::Push => format!("Commits are ready to push ({}).", a.why),
        ActionKind::Merge => format!("{id} is ready to merge ({}).", a.why),
        ActionKind::Decide => format!("{id} has findings to decide ({}).", a.why),
        ActionKind::Review => format!("{id} is ready for review ({}).", a.why),
        ActionKind::Resume | ActionKind::Relaunch => format!("{id} was cut ({}).", a.why),
        ActionKind::CheckStalled => format!("{id} is stalled ({}).", a.why),
        ActionKind::Launch => format!("{id} is ready to launch ({}).", a.why),
        ActionKind::Brief => format!("{id} has no brief ({}).", a.why),
        // The night job names no slice (specialists §8).
        ActionKind::Proof if a.id.is_none() => format!("The night job is due ({}).", a.why),
        ActionKind::Proof => format!("{id} waits for its proof job ({}).", a.why),
        ActionKind::AskOwner => format!("The owner is needed: {}.", a.why),
        _ => format!("{id}: {}.", a.why),
    }
}

/// `a, b, c +2 more`.
fn list(ids: &[String], total: usize) -> String {
    let mut s = ids.join(", ");
    if total > ids.len() {
        s.push_str(&format!(" +{} more", total - ids.len()));
    }
    s
}

/// The card as fact sentences, for hook `additionalContext` and the text of `status --card` (architecture §6.4):
/// states, counts and IDs, never a `do` payload or an imperative, at most [`CARD_TEXT_MAX`] characters. Lines
/// are dropped from the least important up when the text would be longer.
pub fn card_text(c: &StatusCard) -> String {
    let mut lines: Vec<(u8, String)> = Vec::new();
    let i = &c.integration;
    lines.push((
        0,
        format!(
            "Project {} at {}: {} at {}, {} ahead and {} behind the remote, {} changed paths.",
            c.project,
            c.at.format("%Y-%m-%d %H:%M UTC"),
            i.branch,
            if i.head.is_empty() { "(none)" } else { i.head.as_str() },
            i.ahead,
            i.behind,
            i.dirty
        ),
    ));
    if c.hold.active {
        let since = c
            .hold
            .since
            .map(|t| format!(" since {}", t.format("%Y-%m-%d %H:%M UTC")))
            .unwrap_or_default();
        let reason = c
            .hold
            .reason
            .as_deref()
            .map(|r| format!(" ({})", one_line(r, 120)))
            .unwrap_or_default();
        lines.push((0, format!("Work is on hold{since}{reason}.")));
    }
    let b = &c.budget;
    let mut budget = format!("Budget verdict: {}", verdict_word(b.verdict));
    if let Some(p) = b.window_used_pct {
        budget.push_str(&format!(", window {p} % used"));
    }
    if !b.pace.is_empty() {
        budget.push_str(&format!(", pace {}", b.pace));
    }
    if let Some(m) = b.resets_in_min {
        budget.push_str(&format!(", resets in {m} min"));
    }
    budget.push('.');
    lines.push((1, budget));
    if c.running.is_empty() {
        lines.push((2, "Nothing is running.".into()));
    } else {
        let items: Vec<String> = c
            .running
            .iter()
            .map(|r| format!("{} ({}, {} min, {})", r.id, kind_word(r.kind), r.age_min, r.state))
            .collect();
        lines.push((2, format!("Running: {}.", items.join("; "))));
    }
    if let Some(e) = &c.engine {
        let mut line = format!("Engine: {}", e.state.as_str());
        if !e.reason.is_empty() {
            line.push_str(&format!(" ({})", one_line(&e.reason, 120)));
        }
        if !e.running.is_empty() {
            let steps: Vec<String> = e
                .running
                .iter()
                .take(CARD_LIST_MAX)
                .map(|r| match &r.slice {
                    Some(id) => format!("{} {id} ({} min)", r.kind.as_str(), r.age_min),
                    None => format!("{} ({} min)", r.kind.as_str(), r.age_min),
                })
                .collect();
            line.push_str(&format!(", running {}", steps.join("; ")));
        }
        line.push('.');
        lines.push((2, line));
    }
    let r = &c.ready;
    let mut ready: Vec<String> = Vec::new();
    for (word, ids) in [
        ("to merge", &r.merge),
        ("to decide", &r.decide),
        ("to review", &r.review),
        ("to launch", &r.launch),
        ("to brief", &r.brief),
    ] {
        if !ids.is_empty() {
            ready.push(format!("{word} {}", list(ids, ids.len())));
        }
    }
    if r.push > 0 {
        ready.push(format!("{} {} to push", r.push, plural(r.push, "commit", "commits")));
    }
    if !ready.is_empty() {
        lines.push((2, format!("Ready: {}.", ready.join("; "))));
    }
    let o = &c.owner;
    if o.open_questions > 0 || !o.gates_waiting.is_empty() || !o.protected_waiting.is_empty() {
        let mut s = format!(
            "Owner: {} open {}",
            o.open_questions,
            plural(o.open_questions, "question", "questions")
        );
        if !o.gates_waiting.is_empty() {
            s.push_str(&format!("; gates waiting for sign-off: {}", o.gates_waiting.join(", ")));
        }
        if !o.protected_waiting.is_empty() {
            s.push_str(&format!(
                "; protected paths waiting for the owner: {}",
                o.protected_waiting.join(", ")
            ));
        }
        s.push('.');
        lines.push((1, s));
    }
    if o.open_requests > 0 {
        lines.push((2, format!("Requests: {} open, not yet taken in.", o.open_requests)));
    }
    if !o.quote_waiting.is_empty() {
        lines.push((
            2,
            format!("Quote: {}'s slices wait for the owner's go.", o.quote_waiting),
        ));
    }
    for (n, a) in c.next.iter().enumerate() {
        lines.push((3 + u8::try_from(n).unwrap_or(9), one_line(&action_fact(a), 220)));
    }
    for w in &c.warnings {
        lines.push((8, format!("Warning: {}.", one_line(w, 160).trim_end_matches('.'))));
    }
    // Drop the least important lines until the text fits.
    loop {
        let text = join_lines(&lines);
        if text.chars().count() <= CARD_TEXT_MAX || lines.len() <= 1 {
            return clip(&text, CARD_TEXT_MAX);
        }
        let worst = lines
            .iter()
            .enumerate()
            .max_by_key(|(n, (prio, _))| (*prio, *n))
            .map(|(n, _)| n)
            .unwrap_or(0);
        lines.remove(worst);
    }
}

/// `one` for 1, `many` otherwise.
fn plural<N: Into<u64>>(n: N, one: &'static str, many: &'static str) -> &'static str {
    if n.into() == 1 { one } else { many }
}

fn join_lines(lines: &[(u8, String)]) -> String {
    let mut s = lines.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n");
    s.push('\n');
    s
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(2)).collect();
    out.push_str("…\n");
    out
}

fn one_line(s: &str, n: usize) -> String {
    caster_io::text::one_line(s, n)
}

pub(crate) fn verdict_word(v: caster_contracts::economy::Verdict) -> &'static str {
    match v {
        caster_contracts::economy::Verdict::Go => "go",
        caster_contracts::economy::Verdict::Slow => "slow",
        caster_contracts::economy::Verdict::Hold => "hold",
        _ => "unknown",
    }
}

pub(crate) fn kind_word(k: RunKind) -> &'static str {
    match k {
        RunKind::Agent => "agent",
        RunKind::Workflow => "workflow",
        _ => "lane",
    }
}

/// The error for an ID that names no known slice.
pub(crate) fn unknown_slice(id: &str) -> CasterError {
    CasterError::new(ErrorCode::NotFound, format!("no known slice {id}")).with_run("caster slice list")
}
