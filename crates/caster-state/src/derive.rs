//! Stage derivation (architecture §3.3): cockpit's `pipeline::build`, generalised. Known IDs only (the plan, brief
//! files, trailers, ledger events and the commit templates' captures, never free text), the configured ID grammar
//! and commit conventions, trailers before subjects, ledger evidence, and the flags.

use crate::{Evidence, SliceState};
use caster_contracts::flow::{GateRecord, GateResult, PlannedSlice};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::Event;
use caster_contracts::report::{Accepted, LaneReport};
use caster_contracts::state::{EvidenceItem, Flag, RunKind, SliceRow, Stage};
use caster_core::conventions::{CommitKind, Conventions, TRAILER_PLAN, TRAILER_SLICE};
use caster_core::ids::{IdGrammar, Ids, KnownSources};
use caster_io::gitx::CommitInfo;
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};

/// The facts behind a slice's row that `slice show`, `next` and `recover` need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceFacts {
    pub planned: Option<PlannedSlice>,
    /// `<paths.briefs>/<ID>.md`, when it is committed on the integration branch.
    pub brief_path: Option<String>,
    /// The newest commit that briefed the slice.
    pub brief_commit: Option<String>,
    /// The lane branch (without `refs/heads/`) or executor ref holding the slice's own commits.
    pub lane_branch: Option<String>,
    pub lane_head: Option<String>,
    pub lane_kind: Option<RunKind>,
    /// Every lane commit of the slice: lane branch commits, the report's sha, executor ref commits, merge sources.
    pub lane_commits: Vec<String>,
    pub merge_sha: Option<String>,
    pub pushed: bool,
    pub report: Option<LaneReport>,
    pub reported_at: Option<DateTime<Utc>>,
    /// The lane's agent, from the ledger or `lanes.json`.
    pub agent_id: Option<String>,
    pub worktree: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    /// The review file key (`ids.review_key`).
    pub review_key: String,
    /// The recorded review's sha, when the review covers a lane commit of the slice.
    pub review_sha: Option<String>,
    /// The lane commit the engine's fix step left the review's FIX items fixed at (E3): the review then covers the
    /// lane up to it.
    pub fixed_sha: Option<String>,
    pub findings: u32,
    pub undecided: Vec<u32>,
    /// The findings decided `fix`.
    pub fix_items: u32,
    pub gate: Option<GateRecord>,
    /// The executor of the newest run of the slice.
    pub run_executor: Option<String>,
    pub run_active: bool,
    /// The last cut that named the slice with no report since.
    pub cut_at: Option<DateTime<Utc>>,
}

/// The known-ID set of the evidence (architecture §3.2).
pub fn known_ids(e: &Evidence, g: &IdGrammar, c: &Conventions) -> Ids {
    let mut src = KnownSources::default();
    if let Some(plan) = &e.plan {
        src.plan = plan.slice.iter().map(|s| s.id.clone()).collect();
    }
    src.briefs = e.briefs.clone();
    for cm in all_commits(e) {
        for (k, v) in &cm.trailers {
            if k.eq_ignore_ascii_case(TRAILER_SLICE) || k.eq_ignore_ascii_case(TRAILER_PLAN) {
                src.trailers.push(v.trim().to_string());
            }
        }
    }
    src.ledger = ledger_ids(e);
    let mut ids = Ids::from_sources(g, &src);
    let mut add = |raw: &str| {
        if let Some(id) = g.parse(raw.trim()) {
            ids.insert(id);
        }
    };
    for cm in all_commits(e) {
        match c.classify(&cm.subject, &cm.trailers) {
            // A plan's IDs are known from the plan file and its `Caster-Plan` trailers (collected above) only: a
            // plan subject names a track (`Plan G1: …`) and free text, neither of which makes a slice.
            CommitKind::Plan { .. } => {}
            kind => {
                for id in kind_ids(&kind) {
                    add(&id.raw);
                }
            }
        }
    }
    for r in &e.refs {
        if let Some((_, id)) = executor_ref(&r.name) {
            add(id);
        }
    }
    for r in &e.runs {
        add(&r.id);
    }
    for l in &e.lanes {
        if let Some(id) = &l.id {
            add(id);
        }
    }
    if e.config.ids.legacy_studies {
        for s in &e.studies {
            for id in study_ids(s, g, c) {
                add(&id);
            }
        }
    }
    ids
}

/// The integration commits, then every lane and executor ref's own commits.
fn all_commits(e: &Evidence) -> impl Iterator<Item = &CommitInfo> {
    e.commits.iter().chain(e.lane_commits.values().flatten())
}

/// The IDs a commit kind names.
fn kind_ids(k: &CommitKind) -> Vec<SliceId> {
    match k {
        CommitKind::Brief { ids } | CommitKind::Plan { ids } => ids.clone(),
        CommitKind::Lane { id } | CommitKind::Merge { id, .. } => vec![id.clone()],
        _ => Vec::new(),
    }
}

/// The IDs a study commit plans (legacy fallback).
fn study_ids(s: &crate::studies::StudyCommit, g: &IdGrammar, c: &Conventions) -> Vec<String> {
    let study = kind_ids(&c.classify(&s.subject, &[])).into_iter().next();
    let text = format!("{}\n{}", s.subject, s.body);
    crate::studies::planned_ids(study.as_ref(), &text, g)
}

/// Every slice ID a ledger event names.
fn ledger_ids(e: &Evidence) -> Vec<String> {
    let mut out = Vec::new();
    for l in &e.ledger {
        match &l.event {
            Event::LaneStarted(s) => out.extend(s.id.clone()),
            Event::LaneReported(r) => out.push(r.id.clone()),
            Event::LaneStalled(s) => out.push(s.id.clone()),
            Event::Commit(c) => out.extend(c.id.clone()),
            Event::GatePassed(gv) | Event::GateFailed(gv) => out.extend(gv.id.clone()),
            Event::ReviewRecorded(r) => out.push(r.id.clone()),
            Event::FindingDecided(f) => out.push(f.id.clone()),
            Event::AcceptanceRun(a) => out.push(a.id.clone()),
            Event::Merged(m) => out.push(m.id.clone()),
            Event::OwnerAct(a) => out.extend(a.id.clone()),
            Event::Recovered(r) => out.extend(r.ids.iter().cloned()),
            Event::ExecutorRun(r) => out.push(r.id.clone()),
            Event::Cost(c) => out.extend(c.id.clone()),
            _ => {}
        }
    }
    out
}

/// `refs/caster/<executor>/<ID>` as (executor, ID).
pub(crate) fn executor_ref(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("refs/caster/")?;
    let (exec, id) = rest.rsplit_once('/')?;
    (!exec.is_empty() && !id.is_empty()).then_some((exec, id))
}

/// Whether two SHAs name the same commit: equal, or one a prefix (of at least 7 characters) of the other.
pub(crate) fn sha_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = a.len().min(b.len());
    n >= 7 && a[..n].eq_ignore_ascii_case(&b[..n])
}

/// The first seven characters of a SHA.
pub(crate) fn sha7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

/// Whether the commit carries caster trailers (its kind then came from them, not from the subject).
fn source_of(c: &CommitInfo) -> &'static str {
    if c.trailers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("caster-"))
    {
        "trailer"
    } else {
        "subject"
    }
}

/// One slice while it is being derived.
struct Acc {
    id: SliceId,
    items: Vec<EvidenceItem>,
    flags: BTreeSet<Flag>,
    facts: SliceFacts,
    executor: Option<String>,
    updated: Option<DateTime<Utc>>,
    stalled_at: Option<DateTime<Utc>>,
}

impl Acc {
    fn new(id: SliceId, key: String) -> Self {
        let facts = SliceFacts {
            review_key: key,
            ..SliceFacts::default()
        };
        Self {
            id,
            items: Vec::new(),
            flags: BTreeSet::new(),
            facts,
            executor: None,
            updated: None,
            stalled_at: None,
        }
    }

    fn hit(&mut self, stage: Stage, source: &str, detail: String, when: Option<DateTime<Utc>>) {
        let mut it = EvidenceItem::default();
        it.stage = stage;
        it.source = source.to_string();
        it.detail = detail;
        it.matched = true;
        self.items.push(it);
        self.touch(when);
    }

    fn miss(&mut self, stage: Stage, source: &str, detail: String) {
        let mut it = EvidenceItem::default();
        it.stage = stage;
        it.source = source.to_string();
        it.detail = detail;
        it.matched = false;
        self.items.push(it);
    }

    fn touch(&mut self, when: Option<DateTime<Utc>>) {
        if when > self.updated {
            self.updated = when;
        }
    }

    fn stage(&self) -> Stage {
        self.items
            .iter()
            .filter(|i| i.matched)
            .map(|i| i.stage)
            .max()
            .unwrap_or(Stage::Planned)
    }

    fn add_lane_commit(&mut self, sha: &str) {
        if !sha.trim().is_empty() && !self.facts.lane_commits.iter().any(|s| sha_eq(s, sha)) {
            self.facts.lane_commits.push(sha.trim().to_string());
        }
    }

    fn is_lane_commit(&self, sha: &str) -> bool {
        self.facts.lane_commits.iter().any(|s| sha_eq(s, sha))
    }
}

/// Every known slice's stage, flags and evidence chain, in natural ID order.
pub(crate) fn derive_all(e: &Evidence, g: &IdGrammar, c: &Conventions, now: DateTime<Utc>) -> Vec<SliceState> {
    let ids = known_ids(e, g, c);
    let mut map: BTreeMap<String, Acc> = ids
        .iter()
        .map(|id| (id.raw.clone(), Acc::new(id.clone(), g.review_key(id))))
        .collect();
    let cfg = &e.config;
    let branch = cfg.git.integration_branch.as_str();
    let pushed = |sha: &str| e.remote_known && !e.unpushed.contains(sha);

    // The integration branch, oldest first so later commits win.
    for cm in e.commits.iter().rev() {
        let kind = c.classify(&cm.subject, &cm.trailers);
        let src = source_of(cm);
        let s7 = sha7(&cm.sha);
        match kind {
            CommitKind::Brief { ids } => {
                for id in ids {
                    if let Some(a) = map.get_mut(&id.raw) {
                        a.facts.brief_commit = Some(cm.sha.clone());
                        a.hit(Stage::Briefed, src, format!("brief commit {s7} on {branch}"), cm.when);
                    }
                }
            }
            CommitKind::Plan { ids } => {
                for id in ids {
                    if let Some(a) = map.get_mut(&id.raw) {
                        a.hit(Stage::Planned, src, format!("plan commit {s7}"), cm.when);
                    }
                }
            }
            CommitKind::Merge { id, executor, source } => {
                if let Some(a) = map.get_mut(&id.raw) {
                    a.hit(Stage::Merged, src, format!("merge commit {s7} on {branch}"), cm.when);
                    merged_facts(a, &cm.sha, pushed(&cm.sha));
                    if pushed(&cm.sha) {
                        a.hit(
                            Stage::Pushed,
                            "remote",
                            format!("{s7} is on {}/{branch}", cfg.git.remote),
                            cm.when,
                        );
                    }
                    if let Some(s) = source.as_deref() {
                        a.add_lane_commit(s);
                    }
                    if let Some(x) = executor.filter(|x| !x.is_empty()) {
                        a.executor = Some(x);
                    }
                }
            }
            CommitKind::Lane { id } if c.legacy_direct() => {
                if let Some(a) = map.get_mut(&id.raw) {
                    a.hit(
                        Stage::Merged,
                        src,
                        format!("commit {s7} on {branch} (commits.legacy_direct)"),
                        cm.when,
                    );
                    if a.facts.merge_sha.is_none() {
                        merged_facts(a, &cm.sha, pushed(&cm.sha));
                    }
                    a.add_lane_commit(&cm.sha);
                    if pushed(&cm.sha) {
                        a.hit(
                            Stage::Pushed,
                            "remote",
                            format!("{s7} is on {}/{branch}", cfg.git.remote),
                            cm.when,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    // The plan, brief files and legacy studies.
    if let Some(plan) = &e.plan {
        for s in &plan.slice {
            if let Some(a) = map.get_mut(s.id.trim()) {
                a.facts.planned = Some(s.clone());
                a.hit(Stage::Planned, "plan", format!("{} entry", cfg.paths.plan), None);
            }
        }
    }
    for b in &e.briefs {
        if let Some(a) = map.get_mut(b.as_str()) {
            let path = format!("{}/{b}.md", cfg.paths.briefs.trim_end_matches('/'));
            a.hit(Stage::Briefed, "brief", format!("{path} on {branch}"), None);
            a.facts.brief_path = Some(path);
        }
    }
    if cfg.ids.legacy_studies {
        for s in &e.studies {
            for id in study_ids(s, g, c) {
                if let Some(a) = map.get_mut(&id) {
                    a.hit(
                        Stage::Planned,
                        "subject",
                        format!("study commit {}", sha7(&s.sha)),
                        s.when,
                    );
                }
            }
        }
    }

    // Ledger: agents, reports, stalls, commit gates, cuts.
    let mut agent_ids: BTreeMap<String, String> = BTreeMap::new();
    for l in &e.lanes {
        if let (Some(agent), Some(id)) = (&l.agent_id, &l.id) {
            agent_ids.insert(agent.clone(), id.clone());
        }
    }
    for l in &e.ledger {
        match &l.event {
            Event::LaneStarted(s) => {
                if let Some(id) = &s.id {
                    agent_ids.insert(s.agent_id.clone(), id.clone());
                }
            }
            Event::LaneReported(r) => {
                if let Some(agent) = &r.agent_id {
                    agent_ids.entry(agent.clone()).or_insert_with(|| r.id.clone());
                }
            }
            _ => {}
        }
    }
    let mut gate_trees: BTreeMap<String, GateRecord> = BTreeMap::new();
    let mut gate_commits: BTreeMap<String, GateRecord> = BTreeMap::new();
    let mut cuts: Vec<(DateTime<Utc>, Vec<String>)> = Vec::new();
    for l in &e.ledger {
        match &l.event {
            Event::LaneStarted(s) => {
                let id = s.id.clone().or_else(|| agent_ids.get(&s.agent_id).cloned());
                if let Some(a) = id.and_then(|id| map.get_mut(&id)) {
                    a.facts.started_at = Some(l.ts);
                    a.facts.agent_id = Some(s.agent_id.clone()).filter(|x| !x.is_empty());
                    a.facts.worktree = Some(s.worktree.clone()).filter(|x| !x.is_empty());
                    a.touch(Some(l.ts));
                }
            }
            Event::LaneReported(r) => {
                if let Some(a) = map.get_mut(&r.id) {
                    a.facts.reported_at = Some(l.ts);
                    a.facts.report = Some(r.report.clone());
                    if let Some(agent) = &r.agent_id {
                        a.facts.agent_id = Some(agent.clone());
                    }
                    a.add_lane_commit(&r.report.sha);
                    match r.report.accepted {
                        Accepted::Yes | Accepted::Partly => {
                            let word = if r.report.accepted == Accepted::Yes {
                                "yes"
                            } else {
                                "partly"
                            };
                            a.hit(
                                Stage::Built,
                                "ledger",
                                format!("lane.reported accepted {word} at {}", sha7(&r.report.sha)),
                                Some(l.ts),
                            );
                        }
                        _ => a.touch(Some(l.ts)),
                    }
                }
            }
            Event::LaneStalled(s) => {
                if let Some(a) = map.get_mut(&s.id) {
                    a.stalled_at = Some(l.ts);
                }
            }
            Event::Commit(ce) => {
                if let Some(gr) = ce.gate.clone().filter(|gr| gr.result == GateResult::Pass && !gr.dirty) {
                    gate_commits.insert(ce.sha.clone(), gr.clone());
                    if !ce.tree.is_empty() {
                        gate_trees.insert(ce.tree.clone(), gr);
                    }
                }
                if let Some(a) = ce.id.as_ref().and_then(|id| map.get_mut(id))
                    && !e.commits.iter().any(|c| sha_eq(&c.sha, &ce.sha))
                {
                    a.add_lane_commit(&ce.sha);
                }
            }
            Event::GatePassed(gv) if !gv.record.dirty => {
                gate_trees.insert(gv.record.tree.clone(), gv.record.clone());
            }
            Event::Cut(cut) => cuts.push((l.ts, cut.lanes.clone())),
            _ => {}
        }
    }
    for a in map.values_mut() {
        if let Some(t) = a.facts.started_at
            && a.facts.reported_at.is_none_or(|r| r < t)
        {
            let agent = a.facts.agent_id.clone().unwrap_or_default();
            a.hit(
                Stage::Building,
                "ledger",
                format!("lane.started {} with no report since", sha7(&agent)),
                Some(t),
            );
        }
    }

    // Lane branches and executor refs (newest first: the first ref of a slice is its lane).
    for r in &e.refs {
        let own = e.lane_commits.get(&r.name);
        let (kind, exec_id, short) = match executor_ref(&r.name) {
            Some((exec, id)) => (
                RunKind::Executor,
                Some((exec, id)),
                r.name.trim_start_matches("refs/").to_string(),
            ),
            None => {
                let short = r.name.strip_prefix("refs/heads/").unwrap_or(&r.name).to_string();
                let kind = match c.lane_kind(&short) {
                    Some(caster_contracts::config::LaneKind::Workflow) => RunKind::Workflow,
                    _ => RunKind::Agent,
                };
                (kind, None, short)
            }
        };
        let commits: Vec<CommitInfo> = match own {
            Some(cs) => cs.clone(),
            None => {
                // Beyond the logged refs: the tip stands for the lane.
                let mut tip = CommitInfo::default();
                tip.sha = r.sha.clone();
                tip.subject = r.subject.clone();
                tip.when = r.when;
                vec![tip]
            }
        };
        if commits.is_empty() {
            continue;
        }
        let named = commits
            .iter()
            .find_map(|cm| match c.classify(&cm.subject, &cm.trailers) {
                CommitKind::Lane { id } => Some(id.raw),
                _ => None,
            });
        let id = exec_id
            .map(|(_, id)| id.to_string())
            .or(named)
            .or_else(|| lane_id_by_branch(e, &short, &agent_ids));
        let Some(a) = id.and_then(|id| map.get_mut(&id)) else {
            continue;
        };
        for cm in &commits {
            a.add_lane_commit(&cm.sha);
        }
        if a.facts.lane_head.is_some() {
            continue;
        }
        let head = commits
            .first()
            .map(|cm| cm.sha.clone())
            .unwrap_or_else(|| r.sha.clone());
        a.facts.lane_branch = Some(short.clone());
        a.facts.lane_head = Some(head.clone());
        a.facts.lane_kind = Some(kind);
        let src = commits.first().map(source_of).unwrap_or("subject");
        match exec_id {
            Some((exec, id)) => {
                a.executor = Some(exec.to_string());
                let summary = e
                    .runs
                    .iter()
                    .find(|run| run.executor == exec && run.id == id && run.summary.is_some());
                if summary.is_some() {
                    a.hit(
                        Stage::Built,
                        "run",
                        format!("{exec} run summary with fetched ref {short} at {}", sha7(&head)),
                        r.when,
                    );
                } else {
                    a.hit(
                        Stage::Building,
                        "run",
                        format!("fetched ref {short} at {}", sha7(&head)),
                        r.when,
                    );
                }
            }
            None => {
                a.hit(
                    Stage::Building,
                    src,
                    format!("lane commit {} on {short}", sha7(&head)),
                    r.when,
                );
                let tree = e.trees.get(&r.sha).cloned();
                let gate = gate_commits.get(&head).cloned().or_else(|| {
                    tree.as_ref().and_then(|t| {
                        gate_trees.get(t).cloned().or_else(|| {
                            e.gates
                                .iter()
                                .rev()
                                .find(|gr| {
                                    gr.result == GateResult::Pass
                                        && gr.tree == *t
                                        && e.verify_digests.contains(&gr.verify_sha8)
                                })
                                .cloned()
                        })
                    })
                });
                match gate {
                    Some(gr) => {
                        a.hit(
                            Stage::Built,
                            "gate",
                            format!("gate pass for the tree of {} ({})", sha7(&head), gate_mode(&gr)),
                            r.when,
                        );
                        a.facts.gate = Some(gr);
                    }
                    None => {
                        a.flags.insert(Flag::GateMissing);
                    }
                }
            }
        }
    }

    // Executor runs.
    for run in &e.runs {
        let Some(a) = map.get_mut(&run.id) else { continue };
        a.facts.run_executor = Some(run.executor.clone());
        a.executor.get_or_insert_with(|| run.executor.clone());
        if run.active() {
            a.facts.run_active = true;
            let pid = run.lock.as_ref().map_or(0, |l| l.pid);
            let at = run.lock.as_ref().map(|l| l.started_at);
            a.hit(
                Stage::Building,
                "run",
                format!("{} run active (pid {pid})", run.executor),
                at,
            );
        }
        if run.dead() {
            a.flags.insert(Flag::RunDead);
        }
    }

    // Reviews.
    for a in map.values_mut() {
        let Some(rv) = e.reviews.get(&a.facts.review_key) else {
            continue;
        };
        if !rv.id.trim().is_empty() && rv.id.trim() != a.id.raw {
            continue;
        }
        let key = a.facts.review_key.clone();
        if a.is_lane_commit(&rv.sha) {
            a.hit(
                Stage::Reviewed,
                "review",
                format!("reviews/{key}.json at {}", sha7(&rv.sha)),
                None,
            );
            a.facts.review_sha = Some(rv.sha.clone());
            a.facts.fixed_sha = rv
                .fixed
                .as_ref()
                .map(|f| f.sha.trim().to_string())
                .filter(|s| !s.is_empty());
            a.facts.findings = u32::try_from(rv.findings.len()).unwrap_or(u32::MAX);
            a.facts.undecided = caster_formats::review::undecided(rv);
            let fix = |f: &&caster_contracts::review::Finding| {
                f.decision
                    .as_ref()
                    .is_some_and(|d| d.value == caster_contracts::review::DecisionValue::Fix)
            };
            a.facts.fix_items = u32::try_from(rv.findings.iter().filter(fix).count()).unwrap_or(u32::MAX);
        } else {
            a.miss(
                Stage::Reviewed,
                "review",
                format!(
                    "reviews/{key}.json is at {}, not a lane commit of {}",
                    sha7(&rv.sha),
                    a.id.raw
                ),
            );
        }
    }

    // Sign-offs, flags and rows.
    let hold = caster_core::owner::hold_state(&e.ledger);
    let stall_min = f64::from(cfg.lane.stall_min);
    let mut out: Vec<SliceState> = Vec::new();
    for (_, mut a) in map {
        let mut stage = a.stage();
        if stage >= Stage::Merged {
            for gate in &cfg.owner_gates {
                let covers = gate.covers.iter().any(|glob| g.glob_match(glob.trim(), &a.id));
                if covers && caster_core::owner::signed_off(&e.ledger, &gate.name) {
                    a.hit(Stage::SignedOff, "ledger", format!("owner signoff {}", gate.name), None);
                }
            }
            stage = a.stage();
        }
        let open = stage < Stage::Merged;
        if hold.active && stage <= Stage::Briefed {
            a.flags.insert(Flag::Held);
        }
        let rejected = open && a.facts.report.as_ref().is_some_and(|r| r.accepted == Accepted::No);
        if rejected {
            a.flags.insert(Flag::Rejected);
            let diagnosis = e.plan.iter().flat_map(|p| p.slice.iter()).any(|s| {
                s.depends.iter().any(|d| d.trim() == a.id.raw)
                    && (s.title.to_lowercase().contains("diagn") || s.id.to_lowercase().contains("diagn"))
            });
            if diagnosis {
                a.flags.insert(Flag::Diagnose);
            }
        }
        if stage == Stage::Building {
            let agent = a.facts.agent_id.clone().unwrap_or_default();
            let ledger_stall = a.stalled_at.is_some_and(|t| a.facts.reported_at.is_none_or(|r| r < t));
            let idle = e.idle.get(&agent).is_some_and(|m| *m > stall_min);
            let sub = e
                .subagents
                .iter()
                .any(|s| !agent.is_empty() && s.agent_id == agent && s.status == "stalled");
            if ledger_stall || idle || sub {
                a.flags.insert(Flag::Stalled);
            }
        }
        if open {
            let agent = a.facts.agent_id.clone();
            let cut = cuts
                .iter()
                .rev()
                .find(|(_, lanes)| {
                    lanes
                        .iter()
                        .any(|x| x.trim() == a.id.raw || agent.as_deref().is_some_and(|ag| x.trim() == ag))
                })
                .map(|(t, _)| *t);
            if let Some(t) = cut
                && a.facts.reported_at.is_none_or(|r| r < t)
            {
                a.flags.insert(Flag::Cut);
                a.facts.cut_at = Some(t);
            }
            if !a.facts.undecided.is_empty() {
                a.flags.insert(Flag::Undecided);
            }
            // The review covers the lane up to the engine's fix of it, when there is one (E3).
            let covered = a.facts.fixed_sha.as_ref().or(a.facts.review_sha.as_ref());
            if let (Some(rs), Some(head)) = (covered, &a.facts.lane_head)
                && !sha_eq(rs, head)
            {
                a.flags.insert(Flag::StaleReview);
            }
        } else {
            a.flags.remove(&Flag::GateMissing);
        }
        if stage < Stage::Building {
            a.flags.remove(&Flag::GateMissing);
        }
        if a.facts.gate.is_some() {
            a.flags.remove(&Flag::GateMissing);
        }
        add_misses(&mut a, cfg);
        out.push(finish(a, stage, now));
    }
    out.sort_by(|x, y| {
        let gx = g.parse(&x.id.raw).unwrap_or_else(|| x.id.clone());
        let gy = g.parse(&y.id.raw).unwrap_or_else(|| y.id.clone());
        g.sort_key(&gx).cmp(&g.sort_key(&gy))
    });
    out
}

/// A merge (or legacy direct) commit's facts.
fn merged_facts(a: &mut Acc, sha: &str, pushed: bool) {
    a.facts.merge_sha = Some(sha.to_string());
    a.facts.pushed = pushed;
}

/// `full 3m12s` or `fast 41s`.
fn gate_mode(gr: &GateRecord) -> String {
    let mode = match gr.mode {
        caster_contracts::flow::GateMode::Fast => "fast",
        _ => "full",
    };
    let s = gr.seconds;
    if s >= 60 {
        format!("{mode} {}m{:02}s", s / 60, s % 60)
    } else {
        format!("{mode} {s}s")
    }
}

/// The slice a lane branch builds when none of its commits names one: the ledger's `lane.started` or `lanes.json`
/// record for that branch.
fn lane_id_by_branch(e: &Evidence, branch: &str, agent_ids: &BTreeMap<String, String>) -> Option<String> {
    for l in e.ledger.iter().rev() {
        if let Event::LaneStarted(s) = &l.event
            && s.branch.trim().trim_start_matches("refs/heads/") == branch
        {
            if let Some(id) = &s.id {
                return Some(id.clone());
            }
            if let Some(id) = agent_ids.get(&s.agent_id) {
                return Some(id.clone());
            }
        }
    }
    e.lanes
        .iter()
        .find(|l| l.branch.as_deref().map(|b| b.trim_start_matches("refs/heads/")) == Some(branch))
        .and_then(|l| l.id.clone())
}

/// What was looked for at each stage that has no evidence, so `slice explain` shows the whole chain.
fn add_misses(a: &mut Acc, cfg: &caster_contracts::config::ProjectConfig) {
    let has = |a: &Acc, s: Stage| a.items.iter().any(|i| i.stage == s);
    let branch = &cfg.git.integration_branch;
    let looked: [(Stage, &str, String); 8] = [
        (
            Stage::Planned,
            "plan",
            format!("no {} entry and no Caster-Plan trailer", cfg.paths.plan),
        ),
        (
            Stage::Briefed,
            "brief",
            format!(
                "no {}/{}.md on {branch} and no brief commit",
                cfg.paths.briefs.trim_end_matches('/'),
                a.id.raw
            ),
        ),
        (
            Stage::Building,
            "ledger",
            "no running lane, lane commit or executor run".to_string(),
        ),
        (
            Stage::Built,
            "ledger",
            "no accepted report, gated lane commit or finished executor run".to_string(),
        ),
        (
            Stage::Reviewed,
            "review",
            format!("no reviews/{}.json at a lane commit", a.facts.review_key),
        ),
        (Stage::Merged, "trailer", format!("no merge commit on {branch}")),
        (
            Stage::Pushed,
            "remote",
            format!("no merge commit on {}/{branch}", cfg.git.remote),
        ),
        (
            Stage::SignedOff,
            "ledger",
            "no owner signoff for a gate that covers it".to_string(),
        ),
    ];
    for (stage, source, detail) in looked {
        if !has(a, stage) {
            a.miss(stage, source, detail);
        }
    }
    a.items.sort_by_key(|i| i.stage);
}

/// The finished state of one slice.
fn finish(a: Acc, stage: Stage, _now: DateTime<Utc>) -> SliceState {
    let mut row = SliceRow::default();
    row.id = a.id.raw.clone();
    row.track = a.id.track.clone();
    row.title = a.facts.planned.as_ref().map(|p| p.title.clone()).unwrap_or_default();
    row.stage = stage;
    row.flags = a.flags.iter().copied().collect();
    let planned_exec = a
        .facts
        .planned
        .as_ref()
        .map(|p| p.executor.trim().to_string())
        .filter(|x| !x.is_empty());
    row.executor = a
        .executor
        .clone()
        .or(planned_exec)
        .unwrap_or_else(|| caster_core::conventions::PRIMARY_EXECUTOR.to_string());
    row.lane = a.facts.lane_branch.clone();
    row.updated = a.updated;
    SliceState {
        id: a.id,
        row,
        evidence: a.items,
        facts: a.facts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::RunEvidence;
    use caster_contracts::config::{CommitsSection, IdsSection};
    use caster_contracts::exec::RunLock;
    use caster_contracts::review::Review;
    use caster_io::gitx::RefInfo;
    use chrono::Duration;

    fn commit(sha: &str, subject: &str, when: DateTime<Utc>) -> CommitInfo {
        let mut c = CommitInfo::default();
        c.sha = sha.into();
        c.subject = subject.into();
        c.when = Some(when);
        c
    }

    fn conventions() -> (IdGrammar, Conventions) {
        let g = IdGrammar::default();
        let c = Conventions::from_cfg(&CommitsSection::default(), &g).unwrap();
        (g, c)
    }

    fn evidence(commits: Vec<CommitInfo>, unpushed: &[&str]) -> Evidence {
        let mut e = Evidence {
            commits,
            remote_known: true,
            unpushed: unpushed.iter().map(|s| s.to_string()).collect(),
            ..Evidence::default()
        };
        e.integration.branch = "main".into();
        e
    }

    fn exec_ref(e: &mut Evidence, exec: &str, id: &str, sha: &str, subject: &str, when: DateTime<Utc>) {
        let mut r = RefInfo::default();
        r.name = format!("refs/caster/{exec}/{id}");
        r.sha = sha.into();
        r.subject = subject.into();
        r.when = Some(when);
        e.lane_commits.insert(r.name.clone(), vec![commit(sha, subject, when)]);
        e.refs.push(r);
    }

    fn get<'a>(s: &'a [SliceState], id: &str) -> &'a SliceState {
        s.iter()
            .find(|x| x.id.raw == id)
            .unwrap_or_else(|| panic!("{id} derived"))
    }

    #[test]
    fn ids() {
        // A project grammar for IDs like G28-E6B, D1 and W4: one or two capitals and digits, an optional step.
        let mut cfg = IdsSection::default();
        cfg.track = "[A-Z]{1,2}[0-9]+".into();
        cfg.step = "[A-Z]{1,2}[0-9]+[A-Z]?".into();
        let g = IdGrammar::from_cfg(&cfg).unwrap();
        for ok in ["G28-E6B", "D1", "G29-K2", "W4", "G21-S3E", "A1"] {
            assert!(g.is_id(ok), "{ok}");
        }
        for bad in ["Agents", "merged", "G28-", "e6b", "MPFB2x", "G-E1", "Kimi", "ABC1"] {
            assert!(!g.is_id(bad), "{bad}");
        }
        assert_eq!(g.review_key(&g.parse("G28-E6B").unwrap()), "g28-e6b");
        assert_eq!(g.review_key(&g.parse("D1").unwrap()), "d1");
        // Grammar matches are candidates only: free text never creates a slice.
        let (dg, dc) = conventions();
        let now = Utc::now();
        let e = evidence(
            vec![
                commit("c2c2c2c2", "Docs: the UTF8 and SHA256 notes", now),
                commit("c1c1c1c1", "Brief G28-E6B: the brief", now),
            ],
            &[],
        );
        let known: Vec<String> = known_ids(&e, &dg, &dc).iter().map(|i| i.raw.clone()).collect();
        assert_eq!(known, ["G28-E6B"]);
    }

    /// A plan commit made by hand, without trailers, names its track in the subject (`Plan G1: …`): the track is
    /// not a slice, and neither are the IDs its free text mentions. With a `Caster-Plan` trailer the IDs are known.
    #[test]
    fn known_ids_skip_a_plan_subject_without_trailers() {
        let (g, c) = conventions();
        let now = Utc::now();
        let e = evidence(vec![commit("p1p1p1p1", "Plan G1: G1-S1 and G1-S2", now)], &[]);
        assert!(known_ids(&e, &g, &c).is_empty());
        assert!(derive_all(&e, &g, &c, now).is_empty(), "no slice row for the track");
        let mut planned = commit("p2p2p2p2", "Plan G1: the greeting", now);
        planned.trailers = vec![("Caster-Plan".to_string(), "G1-S1".to_string())];
        let e = evidence(vec![planned], &[]);
        let known: Vec<String> = known_ids(&e, &g, &c).iter().map(|i| i.raw.clone()).collect();
        assert_eq!(known, ["G1-S1"]);
        assert_eq!(get(&derive_all(&e, &g, &c, now), "G1-S1").row.stage, Stage::Planned);
    }

    #[test]
    fn subjects() {
        let (_, c) = conventions();
        let ids = |k: CommitKind| kind_ids(&k).into_iter().map(|i| i.raw).collect::<Vec<_>>();
        assert_eq!(
            ids(c.classify("Brief G28-E3C, G29-K2: two executor briefs", &[])),
            ["G28-E3C", "G29-K2"]
        );
        assert_eq!(ids(c.classify("Brief D1: version 0.1.0-alpha end to end", &[])), ["D1"]);
        match c.classify("D1 merged (kimi 7ac0beb): version", &[]) {
            CommitKind::Merge { id, executor, source } => {
                assert_eq!(id.raw, "D1");
                assert_eq!(executor.as_deref(), Some("kimi"));
                assert_eq!(source.as_deref(), Some("7ac0beb"));
            }
            other => panic!("{other:?}"),
        }
        assert!(ids(c.classify("Alpha 0.1 plan merged", &[])).is_empty());
        assert_eq!(ids(c.classify("G21-S2: the parser pinned", &[])), ["G21-S2"]);
        assert!(matches!(
            c.classify("G21-S1 merged (claude 1a2b3c4): the parser", &[]),
            CommitKind::Merge { .. }
        ));
        assert_eq!(c.classify("Docs: the methodology", &[]), CommitKind::Docs);
        // Trailers come first: a subject that says nothing still names its slice.
        let t = vec![
            ("Caster-Slice".to_string(), "G1-S1".to_string()),
            ("Caster-Stage".to_string(), "lane".to_string()),
        ];
        assert_eq!(ids(c.classify("tidy up", &t)), ["G1-S1"]);
        let mut x = commit("abcdef1", "tidy up", Utc::now());
        x.trailers = t;
        assert_eq!(source_of(&x), "trailer");
    }

    #[test]
    fn stages_from_artefacts() {
        let (g, c) = conventions();
        let now = Utc::now();
        let mut e = evidence(
            vec![
                commit("e2e2e2e2", "G30-W3 merged (claude 3c3c3c3): plan", now),
                commit("d1d1d1d1", "D1 merged (kimi 7ac0beb): version", now),
                commit("b2b2b2b2", "Brief G28-E3C, G29-K2: kimi briefs", now),
                commit("b1b1b1b1", "Brief D1: kimi brief", now),
            ],
            &["e2e2e2e2"],
        );
        exec_ref(&mut e, "kimi", "G28-E3C", "a23db0e", "G28-E3C: lock", now);
        let mut r = Review::default();
        r.id = "G28-E3C".into();
        r.sha = "a23db0e".into();
        e.reviews.insert("g28-e3c".into(), r);
        let mut lock = RunLock::default();
        lock.pid = 4242;
        lock.started_at = now;
        let run = RunEvidence {
            executor: "kimi".into(),
            id: "G29-K2".into(),
            lock: Some(lock),
            alive: true,
            ..RunEvidence::default()
        };
        e.runs.push(run);
        let s = derive_all(&e, &g, &c, now);
        assert_eq!(get(&s, "D1").row.stage, Stage::Pushed);
        assert_eq!(get(&s, "G30-W3").row.stage, Stage::Merged);
        assert_eq!(get(&s, "G28-E3C").row.stage, Stage::Reviewed);
        assert_eq!(get(&s, "G28-E3C").row.executor, "kimi");
        assert_eq!(get(&s, "G28-E3C").facts.review_key, "g28-e3c");
        assert_eq!(get(&s, "G28-E3C").row.lane.as_deref(), Some("caster/kimi/G28-E3C"));
        assert_eq!(get(&s, "D1").facts.brief_commit.as_deref(), Some("b1b1b1b1"));
        assert_eq!(get(&s, "D1").facts.merge_sha.as_deref(), Some("d1d1d1d1"));
        assert_eq!(get(&s, "G29-K2").row.stage, Stage::Building);
        assert_eq!(get(&s, "G29-K2").row.executor, "kimi");
        assert!(get(&s, "G29-K2").facts.run_active);
        let order: Vec<&str> = s.iter().map(|x| x.id.raw.as_str()).collect();
        assert_eq!(order, ["D1", "G28-E3C", "G29-K2", "G30-W3"], "natural ID order");
    }

    #[test]
    fn a_slice_commit_on_the_integration_branch_means_it_landed() {
        let (g, c) = conventions();
        let now = Utc::now();
        // Newest first, as git log gives them: early commits made straight on the branch, with no merge subject.
        let mut e = evidence(
            vec![
                commit("9ece55b", "G21-S3B: review fixes; S3 done in STATUS", now),
                commit("8bda93a", "G21-S3B: close out the queue workers", now),
                commit("898816e", "G20-R2T: retry policy (kimi 824075e, merged)", now),
                commit("46d4ac5", "Brief G20-R7, G21-S3B: two briefs", now),
            ],
            &["898816e"],
        );
        exec_ref(
            &mut e,
            "kimi",
            "G20-R2T",
            "824075e",
            "G20-R2T: cover the retry policy",
            now,
        );
        let s = derive_all(&e, &g, &c, now);
        assert_eq!(get(&s, "G21-S3B").row.stage, Stage::Pushed);
        assert_eq!(
            get(&s, "G21-S3B").facts.merge_sha.as_deref(),
            Some("8bda93a"),
            "the first landed commit stands for the merge"
        );
        assert_eq!(
            get(&s, "G20-R2T").row.stage,
            Stage::Merged,
            "on the branch, not yet on the remote"
        );
        assert_eq!(
            get(&s, "G20-R2T").facts.lane_head.as_deref(),
            Some("824075e"),
            "the executor's lane commit wins over the landed copy"
        );
        assert_eq!(
            get(&s, "G20-R7").row.stage,
            Stage::Briefed,
            "a brief alone has not landed"
        );

        // Without commits.legacy_direct a bare commit is a lane commit only.
        let mut strict = CommitsSection::default();
        strict.legacy_direct = false;
        let c2 = Conventions::from_cfg(&strict, &g).unwrap();
        let s2 = derive_all(&e, &g, &c2, now);
        assert_eq!(get(&s2, "G21-S3B").row.stage, Stage::Briefed);
    }

    #[test]
    fn a_slice_pushed_ten_days_ago_still_counts_as_done() {
        let (g, c) = conventions();
        let now = Utc::now();
        let merged = |id: &str, days: i64| {
            commit(
                &format!("{days:0>8}"),
                &format!("{id} merged (claude 1234567): done"),
                now - Duration::days(days),
            )
        };
        let e = evidence(vec![merged("G28-E1", 1), merged("G30-W1", 10)], &[]);
        let s = derive_all(&e, &g, &c, now + Duration::days(30));
        let w1 = get(&s, "G30-W1");
        assert_eq!(w1.row.stage, Stage::Pushed, "no recency window hides finished work");
        assert_eq!(get(&s, "G28-E1").row.stage, Stage::Pushed);
        assert_eq!(
            s.iter().filter(|x| x.row.stage >= Stage::Merged).count(),
            2,
            "both count as done"
        );
        assert_eq!(w1.row.updated, Some(now - Duration::days(10)));
    }

    #[test]
    fn state_shas_compare_by_prefix() {
        assert!(sha_eq("a23db0e", "a23db0e91c"));
        assert!(!sha_eq("a23db0", "a23db0e91c"), "fewer than 7 characters name nothing");
        assert!(!sha_eq("a23db0e", "b23db0e"));
        assert_eq!(executor_ref("refs/caster/kimi/G1-S2"), Some(("kimi", "G1-S2")));
        assert_eq!(executor_ref("refs/heads/x"), None);
    }
}
