//! The proof step (docs/design/specialists.md §7.3 steps 2-9, §7.4): the engine's job that runs a slice's selected
//! exam items on its would-be merge commit, keeps their evidence and records the receipt.
//!
//! - **Start, in the tick** ([`start`]). `next` ranked the slice's proof from [`caster_state::proof::ProofView`]: the
//!   integration head, its `[proof]` and exams, and the selection ([`caster_core::proof::select`] through
//!   `caster_state::proof`). The engine makes the subject (`caster_flow::proof::ProofTrees::subject`; a conflict
//!   fails the step `MERGE_CONFLICT`, and the slice takes the conflict path: a fix step), draws the seed when an
//!   item takes `{seed}` (`caster_adopt::try_nonce`), reads each `threshold_from` at the integration head, and
//!   writes everything a run reads into `job.json` ([`ProofJob`]), digest-pinned: the step's decision, which a
//!   restarted engine reads back. A run the engine can record without running is recorded so, never dropped: a
//!   refused brief `proof:` line or a class item the exam does not define (`missing`), an item that is not armed
//!   (`not_armed`), a `threshold_from` bound that does not read, a judge whose source does not run or whose sources
//!   loop back to it (`missing`).
//! - **Runs, in the worker** ([`work_run`]). The job's first item records the fingerprint. Each other runs one item
//!   in-process: the proof tree prepared again for that item alone (a producer's lane code may have rewritten trusted
//!   files for the items after it), a judge's `{from}` a private copy of its source run's evidence (the run with its
//!   scene, else the source's first-scene run), the instrument run with its pid in `running.json` (so a kill of the
//!   worker or the next worker ends it), its tree killed at [`ITEM_TIMEOUT`]. After the run its artifacts are
//!   hashed and moved out of the tree's scratch to `@ops/evidence/<ID>/<subject>/<run>/` with `manifest.json`
//!   (`caster_contracts::proof::EvidenceManifest`) before the next item runs; over `[proof] evidence_cap_mb` only the
//!   manifest is kept. A runner error (a tree that cannot be prepared, an instrument that cannot start) is the
//!   run's `missing` result with its reason, never the job's failure.
//! - **Receipt, in the tick** ([`receipt`]). The engine compares each value with the integration head's threshold
//!   itself (`caster_core::proof::meets`); an instrument's own `pass` is never read. A timeout, crash, missing
//!   result or unarmed item is a failure, and so is evidence over the cap (`EVIDENCE_TOO_LARGE`). The label is
//!   `passed` when every run passed and some run was selected because the diff touches an exam's class paths or an
//!   item's `affected_by`; `claimed` when every run passed and none was (only the planner's class, a brief line or a
//!   judge's source chose them: a display label); `failed` otherwise. A fingerprint not recorded is no receipt. One
//!   `proof.ran` line names the step, and the step's record keeps its digest (`StepProof::receipt`).

use crate::jobs::{self, ItemResult as JobResult, JobItem, JobSpec, JobTask};
use caster_contracts::config::ProofSection;
use caster_contracts::engine::{StepKind, StepProof, StepRecord};
use caster_contracts::proof::{
    EvidenceFile, EvidenceManifest, ExamItem, Fingerprint, ItemResult, ProofVariation, Receipt, ReceiptItem,
    ReceiptLabel,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_flow::proof::{Harness, ItemCall, ItemEnd, ProofTree, ProofTrees};
use caster_op::{Ctx, EnvFacts, ProjectHandle};
use caster_state::proof::{ProofView, Reason};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one item's instrument runs before its process tree is killed and the item ends `timeout`. No exam field
/// gives one (specialists §7.3), so every item gets the same.
pub const ITEM_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The job item that records the step's fingerprint: the first of every proof job (no item name lacks a `.`).
pub const FINGERPRINT_ITEM: &str = "fingerprint";

/// The evidence of every slice, under the ops dir.
pub const EVIDENCE_DIR: &str = "evidence";

/// A run's manifest, in its evidence directory.
pub const MANIFEST_FILE: &str = "manifest.json";

/// One run of a proof job ([`JobItem::run`]): the item and its settable values; empty for the fingerprint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofRun {
    /// The item, `<specialist>.<name>`; empty for the step's fingerprint.
    #[serde(default)]
    pub item: String,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    /// The job item whose evidence a judge reads through `{from}`, by number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
}

/// One run of the receipt, as the step's start planned it: run by a job item, or recorded without running.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planned {
    pub item: String,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    /// The job item that runs it, by number; none when nothing runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// How it ended when nothing runs.
    #[serde(default)]
    pub result: ItemResult,
    #[serde(default)]
    pub note: String,
}

/// `job.json`'s proof part: what every run reads, all of it decided at the step's start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofJob {
    pub slice: String,
    /// The main checkout, `[engine] worktrees` and the ops dir: absolute.
    pub main_root: String,
    pub worktrees: String,
    pub ops: String,
    /// Full SHAs.
    pub integration: String,
    pub lane_head: String,
    pub subject: String,
    /// The integration head's `[proof]`.
    pub proof: ProofSection,
    /// The definition of every item a job item runs, from the integration head's exams.
    pub items: BTreeMap<String, ExamItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Each `threshold_from`'s bound, read at the integration head, by item.
    #[serde(default)]
    pub bounds: BTreeMap<String, f64>,
    /// Every run the receipt lists: the selection's, in its order, then each refused `proof:` line.
    pub runs: Vec<Planned>,
    /// Some run was selected because the diff touches an exam's class paths or an item's `affected_by`.
    pub covered: bool,
}

/// How a proof run ended, as the runner read it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEnd {
    /// Its `result.json` gave a value.
    Value,
    NotArmed,
    Timeout,
    Crash,
    #[default]
    Missing,
}

/// A proof run's result ([`JobResult::proof`]): never a pass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofResult {
    #[serde(default)]
    pub end: RunEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Why it did not give a value.
    #[serde(default)]
    pub why: String,
    /// Its evidence directory under the ops dir, `/`-separated; empty when it kept none.
    #[serde(default)]
    pub evidence: String,
    /// The bytes of its artifacts.
    #[serde(default)]
    pub bytes: u64,
    /// Its artifacts were over `[proof] evidence_cap_mb`: only their manifest was kept.
    #[serde(default)]
    pub over_cap: bool,
    /// The fingerprint item's reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Fingerprint>,
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn sha7(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

/// A full commit SHA: 40 or 64 lowercase hex characters.
pub(crate) fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One plain path part an evidence directory may be named: `[A-Za-z0-9._@=-]`, at most 200 characters, starting
/// with a letter or digit, not ending in a dot.
pub(crate) fn plain_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'@' | b'=' | b'-'))
}

/// The evidence directory of a run, also its job item's name: the item, then `@<key>=<value>` per value.
fn run_name(item: &str, args: &BTreeMap<String, String>, n: u32) -> String {
    let mut name = item.to_string();
    for (k, v) in args {
        name.push_str(&format!("@{k}={v}"));
    }
    if plain_part(&name) { name } else { format!("run-{n}") }
}

/// Refuses a `job.json` proof part a worker must not act on: paths that are not absolute, SHAs that are not full, a
/// slice that is not one plain path part.
pub fn check_job(job: &ProofJob) -> Result<(), String> {
    for (what, p) in [
        ("main_root", &job.main_root),
        ("worktrees", &job.worktrees),
        ("ops", &job.ops),
    ] {
        if !Path::new(p).is_absolute() || p.split(['/', '\\']).any(|c| c == "..") {
            return Err(format!("its {what} is not an absolute path"));
        }
    }
    for (what, sha) in [
        ("integration", &job.integration),
        ("lane_head", &job.lane_head),
        ("subject", &job.subject),
    ] {
        if !full_sha(sha) {
            return Err(format!("its {what} is not a full commit SHA"));
        }
    }
    if !crate::mech::lane_id_ok(&job.slice) || !plain_part(&job.slice) {
        return Err("its slice is not one plain path part".into());
    }
    Ok(())
}

/// Refuses a proof run a worker must not act on, job item `n` of the job: a name that is no evidence directory, an
/// item or a value outside the plain grammar, a source (`from`) that is not an earlier run (item 1 is the
/// fingerprint).
pub fn check_run(n: u32, name: &str, run: &ProofRun) -> Result<(), String> {
    if run.from.is_some_and(|f| f < 2 || f >= n) {
        return Err("its source is not an earlier run of the job".into());
    }
    if run.item.is_empty() {
        return if name == FINGERPRINT_ITEM && run.args.is_empty() && run.from.is_none() {
            Ok(())
        } else {
            Err("a run with no item is the fingerprint".into())
        };
    }
    if !plain_part(name) || name == FINGERPRINT_ITEM {
        return Err("its name is no evidence directory".into());
    }
    if !plain_part(&run.item) || !run.item.contains('.') {
        return Err("its item is not `<specialist>.<name>`".into());
    }
    if run.args.iter().any(|(k, v)| !plain_part(k) || !plain_part(v)) {
        return Err("a value is not one plain word".into());
    }
    Ok(())
}

/// What a proof step's start decided.
#[derive(Debug, Clone)]
pub(crate) struct Started {
    pub task: JobTask,
    pub proof: StepProof,
}

/// The arguments every selection of `item` runs with: its first scene when it takes `{scene}` (`select`'s rule).
fn first_scene(item: &ExamItem) -> BTreeMap<String, String> {
    match item.scenes.first() {
        Some(s) if item.args.contains("{scene}") => BTreeMap::from([("scene".to_string(), s.clone())]),
        _ => BTreeMap::new(),
    }
}

/// A seed for the step's `{seed}` runs, from OS randomness.
fn draw_seed() -> Result<u32, CasterError> {
    let nonce = caster_adopt::try_nonce()?;
    u32::from_str_radix(nonce.get(..8).unwrap_or_default(), 16)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the drawn seed does not read"))
}

/// The proof step of `slice` that `view` ranked due, for step `step` (module docs): the subject made, the runs
/// planned, the job's items and its `job.json` proof part. `NOT_FOUND` when no proof of the slice is due,
/// `MERGE_CONFLICT` when the lane does not merge into the integration head, the paths in conflict in `conflicts`.
pub(crate) fn start(
    ctx: &Ctx,
    p: &ProjectHandle,
    view: &ProofView,
    ops: &Path,
    step: &str,
    slice: &str,
    conflicts: &mut Vec<String>,
) -> Result<Started, CasterError> {
    let due = view
        .due
        .get(slice)
        .ok_or_else(|| CasterError::new(ErrorCode::NotFound, format!("no proof of {slice} is due")))?;
    if !due.error.is_empty() {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("the proof's selection cannot be read: {}", due.error),
        ));
    }
    let worktrees = crate::mech::worktrees_dir(p);
    let trees = ProofTrees::new(ctx, &p.main_root, &worktrees);
    let outcome = trees.subject(&view.integration, &due.lane_head)?;
    if let caster_flow::proof::SubjectOutcome::Conflicts(paths) = &outcome {
        conflicts.clone_from(paths);
    }
    let subject = outcome.ready()?;
    let mut job = ProofJob {
        slice: slice.to_string(),
        main_root: slash(&p.main_root),
        worktrees: slash(&worktrees),
        ops: slash(ops),
        integration: view.integration.clone(),
        lane_head: due.lane_head.clone(),
        subject: subject.sha.clone(),
        proof: view.proof.clone(),
        covered: due.selection.runs.iter().any(|r| {
            r.reasons
                .iter()
                .any(|w| matches!(w, Reason::Class(_) | Reason::Affected))
        }),
        ..ProofJob::default()
    };
    let at = sha7(&view.integration);
    let git = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env))?;
    // Each run of the selection: a definition to run, or a result recorded now.
    let mut defs: Vec<Option<&ExamItem>> = Vec::new();
    for run in &due.selection.runs {
        let def = view.exams.get(&run.specialist).and_then(|e| e.items.get(&run.item));
        let mut pl = Planned {
            item: run.item.clone(),
            args: run.args.clone(),
            ..Planned::default()
        };
        match def {
            None => pl.note = format!("no item of that name in the exam at {at}"),
            Some(d) => match caster_flow::proof::not_armed(d) {
                Some(why) => {
                    pl.result = ItemResult::NotArmed;
                    pl.note = format!("not armed: {why}");
                }
                None => pl.n = Some(0),
            },
        }
        // A bound `threshold_from` gives is read now, at the integration head: one that does not read leaves a
        // value nothing could judge, so the run is recorded missing instead of run.
        if let Some(f) = def.and_then(|d| d.threshold_from.as_ref()).filter(|_| pl.n.is_some())
            && !job.bounds.contains_key(&run.item)
        {
            let bound = match git.show_file(&view.integration, &f.path) {
                Ok(Some(text)) => caster_state::proof::threshold_value(&f.path, &text, &f.key),
                Ok(None) => Err(format!("{} is not a file at {at}", f.path)),
                Err(e) => Err(format!("{}: {}", e.code.as_str(), e.message)),
            };
            match bound {
                Ok(b) => {
                    job.bounds.insert(run.item.clone(), b);
                }
                Err(why) => {
                    pl.n = None;
                    pl.note = format!("its threshold_from does not read: {why}");
                }
            }
        }
        defs.push(def.filter(|_| pl.n.is_some()));
        job.runs.push(pl);
    }
    // A judge reads its source's run with its own scene, else the source's first-scene run; one whose source does
    // not run is recorded missing.
    let mut from: Vec<Option<usize>> = vec![None; job.runs.len()];
    for i in 0..job.runs.len() {
        let Some(d) = defs[i] else { continue };
        let source = d.from.trim();
        if source.is_empty() || !d.args.contains("{from}") {
            continue;
        }
        let first = due
            .selection
            .runs
            .iter()
            .find(|r| r.item == source)
            .and_then(|r| view.exams.get(&r.specialist))
            .and_then(|e| e.items.get(source))
            .map(first_scene)
            .unwrap_or_default();
        let found = job
            .runs
            .iter()
            .position(|r| r.item == source && r.args == job.runs[i].args)
            .or_else(|| job.runs.iter().position(|r| r.item == source && r.args == first));
        match found.filter(|j| job.runs[*j].n.is_some()) {
            Some(j) => from[i] = Some(j),
            None => {
                job.runs[i].n = None;
                job.runs[i].note = format!("its source {source} does not run in this step");
                defs[i] = None;
            }
        }
    }
    // A judge whose chain of sources comes back to it never runs (the exam lint refuses one; the head may hold one).
    let looped: Vec<bool> = (0..from.len())
        .map(|i| {
            let (mut j, mut hops) = (i, 0);
            while let Some(k) = from[j] {
                hops += 1;
                if k == i || hops > from.len() {
                    return true;
                }
                j = k;
            }
            false
        })
        .collect();
    for ((run, def), looped) in job.runs.iter_mut().zip(defs.iter_mut()).zip(looped) {
        if looped && run.n.is_some() {
            run.n = None;
            run.note = "its chain of sources comes back to it".into();
            *def = None;
        }
    }
    // A judge whose source is recorded without running does not run either, down each chain.
    loop {
        let mut changed = false;
        for i in 0..job.runs.len() {
            if let Some(j) = from[i]
                && job.runs[i].n.is_some()
                && job.runs[j].n.is_none()
            {
                let source = job.runs[j].item.clone();
                job.runs[i].n = None;
                job.runs[i].note = format!("its source {source} does not run in this step");
                defs[i] = None;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // The job's items: the fingerprint, then the runs, every source before the judges that read it.
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(j) = from[i] {
            d += 1;
            i = j;
            if d > job.runs.len() {
                break;
            }
        }
        d
    };
    let mut order: Vec<usize> = (0..job.runs.len()).filter(|i| job.runs[*i].n.is_some()).collect();
    order.sort_by_key(|i| depth(*i));
    let timeout = ITEM_TIMEOUT.as_secs();
    let mut items = vec![JobItem {
        name: FINGERPRINT_ITEM.into(),
        timeout_secs: timeout,
        run: Some(ProofRun::default()),
        ..JobItem::default()
    }];
    let mut number: BTreeMap<usize, u32> = BTreeMap::new();
    for i in &order {
        let n = u32::try_from(items.len() + 1).unwrap_or(u32::MAX);
        number.insert(*i, n);
        job.runs[*i].n = Some(n);
        let pl = &job.runs[*i];
        items.push(JobItem {
            name: run_name(&pl.item, &pl.args, n),
            timeout_secs: timeout,
            run: Some(ProofRun {
                item: pl.item.clone(),
                args: pl.args.clone(),
                from: from[*i].and_then(|j| number.get(&j).copied()),
            }),
            ..JobItem::default()
        });
    }
    // The definitions the runs read, and the seed.
    for (i, d) in defs.iter().enumerate() {
        if let Some(d) = d.filter(|_| job.runs[i].n.is_some()) {
            job.items.insert(job.runs[i].item.clone(), d.clone());
        }
    }
    if job.items.values().any(|d| d.args.contains("{seed}")) {
        job.seed = Some(draw_seed()?);
    }
    for pl in &due.selection.refused {
        job.runs.push(Planned {
            item: pl.line.item.clone(),
            args: pl.line.values.clone(),
            note: format!("a proof: line no exam accepts: {}", pl.why),
            ..Planned::default()
        });
    }
    let mut proof = StepProof::default();
    proof.lane_head = due.lane_head.clone();
    proof.integration = view.integration.clone();
    proof.subject = subject.sha;
    Ok(Started {
        task: JobTask {
            step: step.to_string(),
            kind: StepKind::Proof,
            slice: Some(slice.to_string()),
            items,
            keep_going: true,
            proof: Some(job),
        },
        proof,
    })
}

// ───────────────────────────── the worker

/// `caster-engine job`'s run of proof job item `n` (module docs). Every way it can end is a result: a runner error
/// is the run's `missing`, with its reason.
pub(crate) fn work_run(
    dir: &Path,
    spec: &JobSpec,
    job: &ProofJob,
    n: u32,
    item: &JobItem,
    run: &ProofRun,
    env: &EnvFacts,
) -> JobResult {
    let mut r = JobResult {
        n,
        name: item.name.clone(),
        started_at: Some(Utc::now()),
        code: Some(0),
        ..JobResult::default()
    };
    r.proof = Some(match run_proof(dir, spec, job, n, item, run, env) {
        Ok(p) => p,
        Err(e) => ProofResult {
            why: format!("the proof runner failed: {}: {}", e.code.as_str(), e.message),
            ..ProofResult::default()
        },
    });
    r.ended_at = Some(Utc::now());
    r
}

fn run_proof(
    dir: &Path,
    spec: &JobSpec,
    job: &ProofJob,
    n: u32,
    item: &JobItem,
    run: &ProofRun,
    env: &EnvFacts,
) -> Result<ProofResult, CasterError> {
    let main_root = Path::new(&job.main_root);
    let ctx = caster::context_in(main_root, env.clone())?;
    let trees = ProofTrees::new(&ctx, main_root, Path::new(&job.worktrees));
    if run.item.is_empty() {
        return Ok(ProofResult {
            fingerprint: Some(trees.fingerprint(&spec.step, &job.proof)?),
            ..ProofResult::default()
        });
    }
    let def = job
        .items
        .get(&run.item)
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, format!("job.json defines no item {}", run.item)))?;
    let from = match run.from {
        None => None,
        Some(src) => match source_copy(dir, spec, job, n, src)? {
            Ok(p) => Some(p),
            Err(why) => {
                return Ok(ProofResult {
                    why,
                    ..ProofResult::default()
                });
            }
        },
    };
    let pair = [(run.item.as_str(), def)];
    let harness = Harness {
        integration: &job.integration,
        proof: &job.proof,
        items: &pair,
    };
    let prepared = trees.prepare(ProofTree::for_lease(def.lease), &job.subject, &harness)?;
    let instrument_sha256 = file_sha256(&prepared.dir.join(&def.instrument)).unwrap_or_default();
    let call = ItemCall {
        step: &spec.step,
        name: &run.item,
        values: &run.args,
        from: from.as_deref(),
        seed: job.seed,
        timeout: Duration::from_secs(item.timeout_secs),
    };
    let ran = trees.run_item_noting(&prepared, &harness, &call, &mut |pid| jobs::note_running(dir, n, pid));
    jobs::clear_running(dir);
    let ran = ran?;
    let mut res = ProofResult::default();
    match ran.end {
        ItemEnd::Value(v) => {
            res.end = RunEnd::Value;
            res.value = Some(v);
        }
        ItemEnd::NotArmed(why) => {
            res.end = RunEnd::NotArmed;
            res.why = why;
        }
        ItemEnd::TimedOut => {
            res.end = RunEnd::Timeout;
            res.why = format!("killed at its timeout, {} minutes", item.timeout_secs / 60);
        }
        ItemEnd::Crashed(how) => {
            res.end = RunEnd::Crash;
            res.why = how;
        }
        ItemEnd::Missing(why) => res.why = why,
        _ => res.why = "it ended in a way this engine does not read".into(),
    }
    if let Some(inv) = &ran.invocation {
        let mut argv = vec![slash(&inv.program)];
        argv.extend(inv.args.iter().cloned());
        let mut m = EvidenceManifest::default();
        m.id = job.slice.clone();
        m.step = spec.step.clone();
        m.subject = job.subject.clone();
        m.item = run.item.clone();
        m.args = run.args.clone();
        m.instrument = def.instrument.clone();
        m.instrument_sha256 = instrument_sha256;
        m.argv = argv;
        keep_evidence(job, &item.name, &inv.out, m, &mut res)?;
    }
    Ok(res)
}

/// A file's SHA-256.
fn file_sha256(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| caster_io::fsx::sha256_hex(&b))
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot {what} {}: {}", slash(p), e.kind()))
}

/// The regular files under `dir`, by `/`-separated relative path, with their sizes; a link is never followed nor
/// listed.
fn files_under(dir: &Path) -> Result<Vec<(String, PathBuf, u64)>, CasterError> {
    let mut out = Vec::new();
    let mut todo = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, rel)) = todo.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| io_err("read", &d, &e))?;
        for entry in rd {
            let entry = entry.map_err(|e| io_err("read", &d, &e))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let Ok(m) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if caster_io::fsx::is_link(&m) {
                continue;
            }
            if m.is_dir() {
                todo.push((path, r));
            } else if m.is_file() {
                out.push((r, path, m.len()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Moves the artifacts of a run's `out` into its evidence directory `@ops/evidence/<ID>/<subject>/<name>/`, made
/// fresh, each hashed, with `manifest.json` (module docs); over the cap, only the manifest, which lists them.
fn keep_evidence(
    job: &ProofJob,
    name: &str,
    out: &Path,
    mut m: EvidenceManifest,
    res: &mut ProofResult,
) -> Result<(), CasterError> {
    let files = if caster_io::fsx::real_dir(out) {
        files_under(out)?
    } else {
        Vec::new()
    };
    let total: u64 = files.iter().map(|f| f.2).sum();
    let cap = u64::from(job.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    let rel = format!("{EVIDENCE_DIR}/{}/{}/{name}", job.slice, job.subject);
    let dest = Path::new(&job.ops).join(&rel);
    if std::fs::symlink_metadata(&dest).is_ok() {
        std::fs::remove_dir_all(&dest).map_err(|e| io_err("remove", &dest, &e))?;
    }
    std::fs::create_dir_all(&dest).map_err(|e| io_err("create", &dest, &e))?;
    m.bytes = total;
    m.over_cap = total > cap;
    for (r, path, bytes) in &files {
        let mut f = EvidenceFile::default();
        f.path = r.clone();
        f.bytes = *bytes;
        if !m.over_cap {
            let data = std::fs::read(path).map_err(|e| io_err("read", path, &e))?;
            f.sha256 = caster_io::fsx::sha256_hex(&data);
            let to = dest.join(r);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| io_err("create", parent, &e))?;
            }
            std::fs::write(&to, &data).map_err(|e| io_err("write", &to, &e))?;
            let _ = std::fs::remove_file(path);
        }
        m.files.push(f);
    }
    let text = serde_json::to_vec_pretty(&m)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot serialise an evidence manifest"))?;
    let path = dest.join(MANIFEST_FILE);
    std::fs::write(&path, text).map_err(|e| io_err("write", &path, &e))?;
    res.evidence = rel;
    res.bytes = total;
    res.over_cap = m.over_cap;
    Ok(())
}

/// A private copy of the evidence of job item `src` (a judge's source run) for item `n`'s `{from}`, in
/// `<worktrees>/.proof/tmp/<step>/.from-<n>/`, made fresh; the manifest stays out. `Ok(Err(why))` when the source
/// gave no value or kept no evidence: the judge is `missing`.
fn source_copy(
    dir: &Path,
    spec: &JobSpec,
    job: &ProofJob,
    n: u32,
    src: u32,
) -> Result<Result<PathBuf, String>, CasterError> {
    let name = (src as usize)
        .checked_sub(1)
        .and_then(|i| spec.items.get(i))
        .and_then(|i| i.run.as_ref())
        .map(|r| r.item.clone())
        .unwrap_or_default();
    let read: Option<JobResult> = std::fs::read(caster_state::engine::job_result_path(dir, src))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let Some(p) = read.and_then(|r| r.proof) else {
        return Ok(Err(format!("its source {name} has no result")));
    };
    if p.end != RunEnd::Value || p.evidence.is_empty() || p.over_cap {
        return Ok(Err(format!("its source {name} gave no value and evidence to read")));
    }
    let from = Path::new(&job.ops).join(&p.evidence);
    let to = Path::new(&job.worktrees)
        .join(caster_flow::proof::PROOF_DIR)
        .join(caster_flow::proof::TMP_DIR)
        .join(&spec.step)
        .join(format!(".from-{n}"));
    if std::fs::symlink_metadata(&to).is_ok() {
        std::fs::remove_dir_all(&to).map_err(|e| io_err("remove", &to, &e))?;
    }
    std::fs::create_dir_all(&to).map_err(|e| io_err("create", &to, &e))?;
    for (r, path, _) in files_under(&from)? {
        if r == MANIFEST_FILE {
            continue;
        }
        let dest = to.join(&r);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("create", parent, &e))?;
        }
        std::fs::copy(&path, &dest).map_err(|e| io_err("copy", &path, &e))?;
    }
    Ok(Ok(to))
}

// ───────────────────────────── the receipt

/// The receipt of proof step `rec` from its job's `spec` and `results` (module docs), and the lines of the step's
/// result: the label and every run that did not pass. `Err` when the job is no proof job or a result is missing.
pub(crate) fn receipt(
    rec: &StepRecord,
    spec: &JobSpec,
    results: &[JobResult],
) -> Result<(Receipt, Vec<String>), String> {
    let job = spec.proof.as_ref().ok_or("the step's job is no proof job")?;
    let by_n: BTreeMap<u32, &JobResult> = results.iter().map(|r| (r.n, r)).collect();
    let mut items = Vec::new();
    for pl in &job.runs {
        let mut it = ReceiptItem::default();
        it.item = pl.item.clone();
        it.args = pl.args.clone();
        match pl.n {
            None => {
                it.result = pl.result;
                it.note = pl.note.clone();
            }
            Some(n) => {
                let r = by_n.get(&n).ok_or_else(|| format!("job item {n} has no result"))?;
                judge(job, pl, r, &mut it);
            }
        }
        items.push(it);
    }
    let passed = items.iter().all(|i| i.result == ItemResult::Pass);
    let label = match (passed, job.covered) {
        (true, true) => ReceiptLabel::Passed,
        (true, false) => ReceiptLabel::Claimed,
        _ => ReceiptLabel::Failed,
    };
    // The fingerprint is part of what the receipt claims: without it there is no receipt.
    let first = by_n.get(&1).ok_or("job item 1 (the fingerprint) has no result")?;
    let fingerprint = match (&first.error, first.proof.as_ref()) {
        (None, Some(p)) if p.fingerprint.is_some() => p.fingerprint.clone().unwrap_or_default(),
        (Some(e), _) => return Err(format!("the fingerprint was not recorded: {e}")),
        (None, p) => {
            let why = p
                .map(|p| p.why.as_str())
                .filter(|w| !w.is_empty())
                .unwrap_or("no reason given");
            return Err(format!("the fingerprint was not recorded: {why}"));
        }
    };
    let mut out = Receipt::default();
    out.id = job.slice.clone();
    out.step = rec.step.clone();
    out.lane_head = job.lane_head.clone();
    out.integration = job.integration.clone();
    out.subject = job.subject.clone();
    let mut variation = ProofVariation::default();
    variation.seed = job.seed;
    out.variation = variation;
    out.fingerprint = fingerprint;
    out.label = label;
    let good = items.iter().filter(|i| i.result == ItemResult::Pass).count();
    let mut lines = vec![format!(
        "{}: {good} of {} proof runs passed on {} (lane {}, integration {})",
        label.as_str(),
        items.len(),
        sha7(&job.subject),
        sha7(&job.lane_head),
        sha7(&job.integration)
    )];
    for i in items.iter().filter(|i| i.result != ItemResult::Pass) {
        let args: String = i.args.iter().map(|(k, v)| format!(" {k}={v}")).collect();
        let note = if i.note.is_empty() {
            String::new()
        } else {
            format!(": {}", i.note)
        };
        lines.push(format!("{}{args}: {}{note}", i.item, i.result.as_str()));
    }
    out.items = items;
    Ok((out, lines))
}

/// A run's receipt line from its job result: the engine's comparison of the value with the threshold.
fn judge(job: &ProofJob, pl: &Planned, r: &JobResult, it: &mut ReceiptItem) {
    if let Some(e) = &r.error {
        it.result = ItemResult::Missing;
        it.note = e.clone();
        return;
    }
    let Some(p) = &r.proof else {
        it.result = ItemResult::Missing;
        it.note = "its run recorded no proof result".into();
        return;
    };
    it.value = p.value;
    it.evidence = p.evidence.clone();
    match p.end {
        RunEnd::Value => {
            let (Some(v), Some(def)) = (p.value, job.items.get(&pl.item)) else {
                it.result = ItemResult::Missing;
                it.note = "its value or its definition is missing".into();
                return;
            };
            match caster_state::proof::meets(def, v, job.bounds.get(&pl.item).copied()) {
                Ok((true, _)) if p.over_cap => {
                    it.result = ItemResult::Fail;
                    it.note = over_cap(job, p.bytes);
                }
                Ok((true, _)) => it.result = ItemResult::Pass,
                Ok((false, how)) => {
                    it.result = ItemResult::Fail;
                    it.note = if p.over_cap {
                        format!("{how}; {}", over_cap(job, p.bytes))
                    } else {
                        how
                    };
                }
                Err(why) => {
                    it.result = ItemResult::Missing;
                    it.note = format!("its value cannot be judged: {why}");
                }
            }
        }
        RunEnd::NotArmed => {
            it.result = ItemResult::NotArmed;
            it.note = p.why.clone();
        }
        RunEnd::Timeout => {
            it.result = ItemResult::Timeout;
            it.note = p.why.clone();
        }
        RunEnd::Crash => {
            it.result = ItemResult::Crash;
            it.note = p.why.clone();
        }
        _ => {
            it.result = ItemResult::Missing;
            it.note = p.why.clone();
        }
    }
}

fn over_cap(job: &ProofJob, bytes: u64) -> String {
    format!(
        "{}: its evidence is {bytes} bytes, over the {} MB cap; only its manifest was kept",
        ErrorCode::EvidenceTooLarge.as_str(),
        job.proof.evidence_cap_mb
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(threshold: Option<f64>) -> ExamItem {
        let mut i = ExamItem::default();
        i.args = "{out}".into();
        if let Some(v) = threshold {
            let mut t = caster_contracts::proof::ExamThreshold::default();
            t.value = Some(v);
            t.direction = Some(caster_contracts::proof::ThresholdDirection::HigherIsTighter);
            i.threshold.insert("score".into(), t);
        }
        i
    }

    fn planned(item: &str, n: Option<u32>, result: ItemResult, note: &str) -> Planned {
        Planned {
            item: item.into(),
            args: BTreeMap::new(),
            n,
            result,
            note: note.into(),
        }
    }

    fn ran(n: u32, end: RunEnd, value: Option<f64>, why: &str) -> JobResult {
        JobResult {
            n,
            name: format!("item-{n}"),
            code: Some(0),
            proof: Some(ProofResult {
                end,
                value,
                why: why.into(),
                ..ProofResult::default()
            }),
            ..JobResult::default()
        }
    }

    #[test]
    fn proof_receipt_maps_every_end_and_judges_values_itself() {
        let mut job = ProofJob {
            slice: "G1-S1".into(),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            covered: true,
            ..ProofJob::default()
        };
        for name in ["a.pass", "a.low", "a.slow", "a.cut"] {
            job.items.insert(name.into(), item(Some(2.0)));
        }
        job.runs = vec![
            planned("a.pass", Some(2), ItemResult::Missing, ""),
            planned("a.low", Some(3), ItemResult::Missing, ""),
            planned("a.slow", Some(4), ItemResult::Missing, ""),
            planned("a.cut", Some(5), ItemResult::Missing, ""),
            planned(
                "a.unarmed",
                None,
                ItemResult::NotArmed,
                "not armed: it has no threshold",
            ),
            planned(
                "a.asked",
                None,
                ItemResult::Missing,
                "a proof: line no exam accepts: ...",
            ),
        ];
        let mut fp = ran(1, RunEnd::Missing, None, "");
        fp.proof.as_mut().unwrap().fingerprint = Some(Fingerprint::default());
        let mut cut = ran(5, RunEnd::Value, Some(3.0), "");
        cut.error = Some(jobs::INTERRUPTED.into());
        let results = vec![
            fp,
            ran(2, RunEnd::Value, Some(2.5), ""),
            ran(3, RunEnd::Value, Some(1.0), ""),
            ran(4, RunEnd::Timeout, None, "killed at its timeout, 30 minutes"),
            cut,
        ];
        let spec = JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        let mut rec = StepRecord::default();
        rec.step = "20260101-0001-proof-G1-S1".into();
        let (r, lines) = receipt(&rec, &spec, &results).unwrap();
        let got: Vec<(&str, ItemResult)> = r.items.iter().map(|i| (i.item.as_str(), i.result)).collect();
        assert_eq!(
            got,
            [
                ("a.pass", ItemResult::Pass),
                ("a.low", ItemResult::Fail),
                ("a.slow", ItemResult::Timeout),
                ("a.cut", ItemResult::Missing),
                ("a.unarmed", ItemResult::NotArmed),
                ("a.asked", ItemResult::Missing),
            ]
        );
        assert_eq!(r.items[1].note, "score 1, at least 2");
        assert_eq!(
            r.items[3].note,
            jobs::INTERRUPTED,
            "a runner's own failure is a failed run"
        );
        assert_eq!(r.label, ReceiptLabel::Failed);
        assert_eq!(r.step, rec.step);
        assert_eq!(lines.len(), 6, "{lines:#?}");

        // Every run passing: `passed` when the diff touched an exam's paths, `claimed` when nothing but the
        // planner's class or a brief line chose them.
        job.runs.truncate(1);
        let spec = JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        assert_eq!(receipt(&rec, &spec, &results).unwrap().0.label, ReceiptLabel::Passed);
        job.covered = false;
        let spec = JobSpec {
            proof: Some(job),
            ..JobSpec::default()
        };
        assert_eq!(receipt(&rec, &spec, &results).unwrap().0.label, ReceiptLabel::Claimed);
        // A run with no result is no receipt, and neither is a fingerprint that was not recorded.
        assert!(receipt(&rec, &spec, &results[..1]).is_err());
        let mut lost = results.clone();
        lost[0] = ran(1, RunEnd::Missing, None, "the proof runner failed: CONFIG_INVALID: x");
        let why = receipt(&rec, &spec, &lost).unwrap_err();
        assert!(why.contains("CONFIG_INVALID"), "{why}");
    }

    #[test]
    fn proof_runs_name_plain_evidence_dirs() {
        let args = BTreeMap::from([("scene".to_string(), "lobby".to_string())]);
        assert_eq!(run_name("a.shot", &args, 2), "a.shot@scene=lobby");
        assert_eq!(run_name("a.shot", &BTreeMap::new(), 2), "a.shot");
        let bad = BTreeMap::from([("scene".to_string(), "x/../y".to_string())]);
        assert_eq!(run_name("a.shot", &bad, 7), "run-7");
        let run = ProofRun {
            item: "a.shot".into(),
            args,
            from: None,
        };
        check_run(3, "a.shot@scene=lobby", &run).unwrap();
        assert!(check_run(3, "../x", &run).is_err());
        assert!(check_run(3, FINGERPRINT_ITEM, &run).is_err());
        check_run(1, FINGERPRINT_ITEM, &ProofRun::default()).unwrap();
        assert!(check_run(1, "other", &ProofRun::default()).is_err());
        // A judge's source is an earlier run, never the fingerprint, itself or a later one.
        let judge = |from| ProofRun {
            item: "a.judge".into(),
            args: BTreeMap::new(),
            from: Some(from),
        };
        check_run(3, "a.judge", &judge(2)).unwrap();
        for from in [0, 1, 3, 4] {
            assert!(check_run(3, "a.judge", &judge(from)).is_err(), "from {from}");
        }
    }
}
