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
//!   refused brief `proof:` line, a class item the exam does not define or an item of an exam the integration head's
//!   config does not lint clean (`missing`, SP14.c; `next` holds the work such an exam guards), an item that is not
//!   armed (`not_armed`), a `threshold_from` bound that does not read, a judge whose source does not run or whose
//!   sources loop back to it (`missing`).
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
//! - **Fail-to-pass** (§7.3 step 8). A run selected for a class (its paths touched, or the planner's class) whose
//!   `fail_to_pass` lists the item also runs on the integration head itself, the same overlay, its judge sources down
//!   `from` with it; those base runs come first in the job, before the slice's own code runs in the trees. The item
//!   must fail there: a value the engine judges off its threshold. One that passes there fails the receipt ("passes
//!   without the change"); a base run that times out, crashes, gives no value or is not armed shows nothing, and the
//!   item ends `missing`. A base reading is cached in `@ops/proof/base-cache.json` ([`BaseCache`]) by item,
//!   arguments, definition hash ([`definition_hash`]) and integration head, so the next slice on the same head reuses
//!   it; lane code can write the ops dir (§7.9), so an entry counts only when the done proof step it names, its
//!   `job.json` (digest-pinned by the step's record), the run there and its result file, judged again, all give it
//!   ([`cached_base`]); anything else is a miss, and the item runs again. Only a pass or a fail is cached, never a
//!   seeded run's, only after the step is recorded done, and a reading taken under another fingerprint than the
//!   step's fails the step without a receipt and is forgotten, so the next proof runs it again. Running the base
//!   first keeps this slice's code out of the trees until then; the job's result files stay writable by lane code
//!   while its runs go on, as every result file is (§7.9).

use crate::jobs::{self, ItemResult as JobResult, JobItem, JobSpec, JobTask};
use caster_contracts::config::ProofSection;
use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
use caster_contracts::proof::{
    EvidenceFile, EvidenceManifest, Exam, ExamItem, ExamItemKind, Fingerprint, ItemResult, KillExpect, KillRow,
    KillTable, MutantDraw, MutantRange, ProofVariation, Receipt, ReceiptItem, ReceiptLabel,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_flow::proof::{Harness, ItemCall, ItemEnd, OperatorCall, OperatorEnd, ProofTree, ProofTrees};
use caster_op::{Ctx, EnvFacts, ProjectHandle};
use caster_state::proof::{ProofView, Reason, SelectedRun};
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

/// The base cache's directory under the ops dir, and its file there (module docs).
pub const BASE_CACHE_DIR: &str = "proof";
pub const BASE_CACHE_FILE: &str = "base-cache.json";

/// The version of [`BaseCache`] this engine reads and writes.
pub const BASE_CACHE_VERSION: u32 = 1;

/// The most entries the base cache keeps: the newest.
pub const BASE_CACHE_MAX: usize = 256;

/// The largest base cache file the engine reads; a larger one reads as empty.
const BASE_CACHE_MAX_BYTES: u64 = 1024 * 1024;

/// The largest job result file a cache entry's check reads (the worker's are at most 64 KiB).
const RESULT_MAX_BYTES: u64 = 256 * 1024;

/// What a base run's job item name ends with.
const BASE_SUFFIX: &str = "@base";

/// What a kill table row's job item name starts with, before the row's number from 1.
const KILL_PREFIX: &str = "kill-";

/// Where a mutant operator is, by its name, under the instrument paths (§7.6): `<dir>/<op>.<ext>`.
pub const MUTATE_DIR: &str = "tools/proof/mutate";

/// The largest Git LFS pointer file.
const LFS_POINTER_MAX: usize = 1024;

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
    /// It runs on the integration head itself, not on the subject (fail-to-pass, module docs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub base: bool,
    /// The kill table row it runs (`ProofJob::kill`'s `rows`, by index): its judge against a golden, a known-bad or a
    /// mutant (module docs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
}

/// One run of the receipt, as the step's start planned it: run by a job item, or recorded without running.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// A fail-to-pass run's reading on the integration head: how the step gets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<BasePlan>,
}

/// How a fail-to-pass run gets its reading on the integration head (module docs): a job item of the step, or the
/// base cache.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BasePlan {
    /// The cache key's definition hash ([`definition_hash`]).
    pub definition: String,
    /// The job item that runs it on the integration head, by number; none when the cache gave the reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// The reading the cache gave, checked at the step's start ([`cached_base`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached: Option<BaseReading>,
}

/// A run's reading on the integration head, as the engine judged it, and the proof step whose job took it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseReading {
    #[serde(default)]
    pub result: ItemResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Why it did not pass.
    #[serde(default)]
    pub note: String,
    pub step: String,
    /// Its job item in that step's job.
    pub n: u32,
    /// The SHA-256 of that step's fingerprint ([`fingerprint_digest`]).
    pub fingerprint: String,
}

/// `@ops/proof/base-cache.json`: the base readings of fail-to-pass runs, oldest first (module docs). Not a
/// contract: the engine alone reads and writes it, and checks every entry against its own records before using it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseCache {
    pub v: u32,
    #[serde(default)]
    pub entries: Vec<BaseEntry>,
}

/// One cached base reading: its key (item, arguments, definition hash, integration head) and the reading.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseEntry {
    pub item: String,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    pub definition: String,
    /// The integration head, a full SHA.
    pub integration: String,
    pub reading: BaseReading,
}

impl BaseEntry {
    fn same_key(&self, o: &BaseEntry) -> bool {
        self.item == o.item
            && self.args == o.args
            && self.definition == o.definition
            && self.integration == o.integration
    }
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
    /// The kill table the step runs, when the slice changes exam data (module docs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill: Option<KillPlan>,
}

/// The kill table of a proof step (§7.6), all of it decided at the step's start: the candidate exams read at the
/// subject, each row's judge and the files its `{from}` holds, each mutant's operator and drawn parameters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KillPlan {
    /// The candidate exams, by path.
    #[serde(default)]
    pub exams: Vec<String>,
    /// The definition of every judge a row runs, from the candidate exams.
    #[serde(default)]
    pub items: BTreeMap<String, ExamItem>,
    /// Each `threshold_from` bound of those, read at the integration head, by item.
    #[serde(default)]
    pub bounds: BTreeMap<String, f64>,
    #[serde(default)]
    pub rows: Vec<KillCase>,
}

/// One row of a kill table as the step's start planned it: run by a job item, or recorded without running.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KillCase {
    /// The judge item; empty for a row that stands for a file that does not read (the exam, the mutant specs).
    #[serde(default)]
    pub item: String,
    /// The row's `against` (`caster_contracts::proof::KillRow`).
    pub against: String,
    #[serde(default)]
    pub expect: KillExpect,
    /// The values the judge's settable placeholders take: its first scene.
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    /// Each file its `{from}` holds: the repository path at the subject, then its place under `{from}`.
    #[serde(default)]
    pub files: Vec<(String, String)>,
    /// The mutant made first, for a mutant row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutant: Option<MutantPlan>,
    /// The job item that runs it, by number; none when nothing runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// Why it does not run (the row is then not `ok`).
    #[serde(default)]
    pub note: String,
}

/// A mutant to make before its row's judge runs: the operator, the golden's place under `{from}`, which the mutant
/// replaces, and the parameters drawn at the step's start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutantPlan {
    /// The operator, a repository path at the integration head (`tools/proof/mutate/<op>.<ext>`).
    pub operator: String,
    /// Its name, as the spec writes it.
    pub op: String,
    /// The golden, as the spec writes it (under the specialist's `proof/`).
    pub golden: String,
    /// The golden's place under `{from}`: the mutant is written there.
    pub replaces: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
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
    if run.row.is_some() && (run.from.is_some() || run.base || !name.starts_with(KILL_PREFIX)) {
        return Err("a kill table row reads no other run, runs on the subject and is named `kill-<n>`".into());
    }
    if run.item.is_empty() {
        return if name == FINGERPRINT_ITEM
            && run.args.is_empty()
            && run.from.is_none()
            && !run.base
            && run.row.is_none()
        {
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
            // An exam the lint refuses at the integration head never runs (SP14.c): its instrument or its inputs may
            // be files a lane writes. `next` holds the work it guards, so this only fails closed.
            _ if view.invalid.contains_key(&run.specialist) => {
                pl.note = format!("the exam of {} at {at} cannot be used (EXAM_INVALID)", run.specialist);
            }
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
    // The definitions the runs read, and the seed (a fail-to-pass run's key holds it).
    for (i, d) in defs.iter().enumerate() {
        if let Some(d) = d.filter(|_| job.runs[i].n.is_some()) {
            job.items.insert(job.runs[i].item.clone(), d.clone());
        }
    }
    // The kill table (§7.6): planned now, from the subject's exam data, its rows numbered after the selection's runs.
    let mut kill = if due.kill {
        Some(plan_kill(&git, view, &job.subject, &due.lane_head)?)
    } else {
        None
    };
    let judges = kill.iter().flat_map(|k| k.items.values());
    if job.items.values().chain(judges).any(|d| d.args.contains("{seed}")) {
        job.seed = Some(draw_seed()?);
    }
    // Fail-to-pass (§7.3 step 8): a run its class lists in `fail_to_pass` also runs on the integration head, its
    // judge sources with it, unless the base cache holds a reading the engine's own records give. `base` lists the
    // base runs, each a run of the slice's (by index) and its own source among them, every source first.
    let cache = read_base_cache(ops);
    let mut base: Vec<(usize, Option<usize>)> = Vec::new();
    let mut ftp: Vec<(usize, usize)> = Vec::new();
    for i in 0..due.selection.runs.len() {
        if job.runs[i].n.is_none() || !fail_to_pass(&due.selection.runs[i], &view.exams) {
            continue;
        }
        let mut chain = vec![i];
        while let Some(k) = chain.last().and_then(|j| from[*j]) {
            if chain.contains(&k) {
                break;
            }
            chain.push(k);
        }
        let links: Vec<(&str, &BTreeMap<String, String>)> = chain
            .iter()
            .map(|j| (job.runs[*j].item.as_str(), &job.runs[*j].args))
            .collect();
        let definition = definition_hash(&job, &links);
        let cached = cached_base(
            ops,
            &cache,
            &job.runs[i].item,
            &job.runs[i].args,
            &definition,
            &job.integration,
        );
        if cached.is_none() {
            let mut source = None;
            for j in chain.iter().rev() {
                let at = match base.iter().position(|(k, _)| k == j) {
                    Some(at) => at,
                    None => {
                        base.push((*j, source));
                        base.len() - 1
                    }
                };
                source = Some(at);
            }
            if let Some(at) = source {
                ftp.push((i, at));
            }
        }
        job.runs[i].base = Some(BasePlan {
            definition,
            n: None,
            cached,
        });
    }
    // The job's items: the fingerprint, the base runs, then the slice's runs, every source before the judges that
    // read it.
    let timeout = ITEM_TIMEOUT.as_secs();
    let mut items = vec![JobItem {
        name: FINGERPRINT_ITEM.into(),
        timeout_secs: timeout,
        run: Some(ProofRun::default()),
        ..JobItem::default()
    }];
    let base_n = |at: usize| u32::try_from(at + 2).unwrap_or(u32::MAX);
    for (at, (j, source)) in base.iter().enumerate() {
        let pl = &job.runs[*j];
        let name = format!("{}{BASE_SUFFIX}", run_name(&pl.item, &pl.args, base_n(at)));
        items.push(JobItem {
            name: if plain_part(&name) {
                name
            } else {
                format!("run-{}{BASE_SUFFIX}", base_n(at))
            },
            timeout_secs: timeout,
            run: Some(ProofRun {
                item: pl.item.clone(),
                args: pl.args.clone(),
                from: source.map(base_n),
                base: true,
                row: None,
            }),
            ..JobItem::default()
        });
    }
    for (i, at) in ftp {
        if let Some(b) = job.runs[i].base.as_mut() {
            b.n = Some(base_n(at));
        }
    }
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
                base: false,
                row: None,
            }),
            ..JobItem::default()
        });
    }
    if let Some(k) = kill.as_mut() {
        for (r, row) in k.rows.iter_mut().enumerate() {
            if !row.note.is_empty() || row.item.is_empty() {
                continue;
            }
            if items.len() >= jobs::MAX_ITEMS {
                row.note = format!("over the {} items one proof job runs", jobs::MAX_ITEMS);
                continue;
            }
            let n = u32::try_from(items.len() + 1).unwrap_or(u32::MAX);
            row.n = Some(n);
            items.push(JobItem {
                name: format!("{KILL_PREFIX}{}", r + 1),
                timeout_secs: timeout,
                run: Some(ProofRun {
                    item: row.item.clone(),
                    args: row.args.clone(),
                    row: u32::try_from(r).ok(),
                    ..ProofRun::default()
                }),
                ..JobItem::default()
            });
        }
    }
    job.kill = kill;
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
    if let Some(row) = run.row {
        return run_kill_row(dir, spec, job, n, item, run, row, &ctx, &trees);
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
    // A base run measures the integration head itself, under the same overlay.
    let subject = if run.base { &job.integration } else { &job.subject };
    let prepared = trees.prepare(ProofTree::for_lease(def.lease), subject, &harness)?;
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
    let mut res = ended(&ran.end, item.timeout_secs);
    if let Some(inv) = &ran.invocation {
        let mut argv = vec![slash(&inv.program)];
        argv.extend(inv.args.iter().cloned());
        let mut m = EvidenceManifest::default();
        m.id = job.slice.clone();
        m.step = spec.step.clone();
        m.subject = subject.clone();
        m.item = run.item.clone();
        m.args = run.args.clone();
        m.instrument = def.instrument.clone();
        m.instrument_sha256 = instrument_sha256;
        m.argv = argv;
        keep_evidence(job, subject, &item.name, &inv.out, m, &mut res)?;
    }
    Ok(res)
}

/// The result of a run that ended `end` (`timeout_secs` its item's timeout), before any evidence is kept.
fn ended(end: &ItemEnd, timeout_secs: u64) -> ProofResult {
    let mut res = ProofResult::default();
    match end {
        ItemEnd::Value(v) => {
            res.end = RunEnd::Value;
            res.value = Some(*v);
        }
        ItemEnd::NotArmed(why) => {
            res.end = RunEnd::NotArmed;
            res.why = why.clone();
        }
        ItemEnd::TimedOut => {
            res.end = RunEnd::Timeout;
            res.why = format!("killed at its timeout, {} minutes", timeout_secs / 60);
        }
        ItemEnd::Crashed(how) => {
            res.end = RunEnd::Crash;
            res.why = how.clone();
        }
        ItemEnd::Missing(why) => res.why = why.clone(),
        _ => res.why = "it ended in a way this engine does not read".into(),
    }
    res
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

/// Moves the artifacts of a run's `out` into its evidence directory `@ops/evidence/<ID>/<subject>/<name>/` (a base
/// run's subject is the integration head), made fresh, each hashed, with `manifest.json` (module docs); over the cap,
/// only the manifest, which lists them.
fn keep_evidence(
    job: &ProofJob,
    subject: &str,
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
    let rel = format!("{EVIDENCE_DIR}/{}/{subject}/{name}", job.slice);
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
    let fingerprint = recorded_fingerprint(&by_n)?;
    let digest = fingerprint_digest(&fingerprint);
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
        // Only a run that passed on the subject is judged by its base reading.
        if let Some(b) = pl.base.as_ref().filter(|_| it.result == ItemResult::Pass) {
            let reading = base_of(job, &rec.step, pl, b, &by_n, &digest)?;
            fail_on_base(job, &reading, &mut it);
        }
        items.push(it);
    }
    let passed = items.iter().all(|i| i.result == ItemResult::Pass);
    let label = match (passed, job.covered) {
        (true, true) => ReceiptLabel::Passed,
        (true, false) => ReceiptLabel::Claimed,
        _ => ReceiptLabel::Failed,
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

/// The fingerprint job item 1 recorded: part of what the receipt claims, so without it there is no receipt.
fn recorded_fingerprint(by_n: &BTreeMap<u32, &JobResult>) -> Result<Fingerprint, String> {
    let first = by_n.get(&1).ok_or("job item 1 (the fingerprint) has no result")?;
    match (&first.error, first.proof.as_ref()) {
        (None, Some(p)) if p.fingerprint.is_some() => Ok(p.fingerprint.clone().unwrap_or_default()),
        (Some(e), _) => Err(format!("the fingerprint was not recorded: {e}")),
        (None, p) => {
            let why = p
                .map(|p| p.why.as_str())
                .filter(|w| !w.is_empty())
                .unwrap_or("no reason given");
            Err(format!("the fingerprint was not recorded: {why}"))
        }
    }
}

/// The SHA-256 of a fingerprint's JSON: two steps measured under the same fingerprint when their digests are equal.
pub(crate) fn fingerprint_digest(f: &Fingerprint) -> String {
    caster_io::fsx::sha256_hex(&serde_json::to_vec(f).unwrap_or_default())
}

// ───────────────────────────── fail-to-pass

/// Whether `run` is a fail-to-pass run: selected for a class of its exam (the diff touches its paths, or it is the
/// planner's class) whose `fail_to_pass` lists the item. A run selected only by `affected_by`, a brief line or a
/// judge's need is not one.
fn fail_to_pass(run: &SelectedRun, exams: &BTreeMap<String, Exam>) -> bool {
    let Some(exam) = exams.get(&run.specialist) else {
        return false;
    };
    run.reasons.iter().any(|w| match w {
        Reason::Class(c) | Reason::Planned(c) => {
            exam.classes.get(c).is_some_and(|k| k.fail_to_pass.contains(&run.item))
        }
        _ => false,
    })
}

/// The hash a base reading is cached under besides its item, its arguments and the integration head: everything else
/// its result depends on. The integration head's `[proof]`; each run of `chain` (the fail-to-pass run, then its judge
/// sources down `from`) with its item, arguments, definition and `threshold_from` bound; and the step's seed when one
/// of them takes `{seed}`, so a seeded run reuses no reading of another seed.
pub(crate) fn definition_hash(job: &ProofJob, chain: &[(&str, &BTreeMap<String, String>)]) -> String {
    #[derive(Serialize)]
    struct Link<'a> {
        item: &'a str,
        args: &'a BTreeMap<String, String>,
        definition: Option<&'a ExamItem>,
        bound: Option<f64>,
    }
    #[derive(Serialize)]
    struct Key<'a> {
        v: u32,
        proof: &'a ProofSection,
        chain: Vec<Link<'a>>,
        seed: Option<u32>,
    }
    let seed = job.seed.filter(|_| seeded(job, chain));
    let chain: Vec<Link<'_>> = chain
        .iter()
        .map(|(item, args)| Link {
            item,
            args,
            definition: job.items.get(*item),
            bound: job.bounds.get(*item).copied(),
        })
        .collect();
    let key = Key {
        v: BASE_CACHE_VERSION,
        proof: &job.proof,
        chain,
        seed,
    };
    caster_io::fsx::sha256_hex(&serde_json::to_vec(&key).unwrap_or_default())
}

/// Whether a run of `chain` takes the step's `{seed}`: its reading holds that seed, so it is never cached (no later
/// step draws the same one).
fn seeded(job: &ProofJob, chain: &[(&str, &BTreeMap<String, String>)]) -> bool {
    job.seed.is_some()
        && chain
            .iter()
            .any(|(item, _)| job.items.get(*item).is_some_and(|d| d.args.contains("{seed}")))
}

/// The chain of base run `n` of `spec`: its item and arguments, then each source's down `from`, every one a base
/// run; `None` for anything else.
fn base_chain(spec: &JobSpec, n: u32) -> Option<Vec<(&str, &BTreeMap<String, String>)>> {
    let at = |n: u32| (n as usize).checked_sub(1).and_then(|i| spec.items.get(i));
    let mut chain = Vec::new();
    let mut next = Some(n);
    while let Some(k) = next {
        let run = at(k)?.run.as_ref()?;
        if !run.base || run.item.is_empty() || chain.len() >= spec.items.len() {
            return None;
        }
        chain.push((run.item.as_str(), &run.args));
        next = run.from;
    }
    Some(chain)
}

/// A file of the ops dir lane code may have written, read only when it is a regular file of at most `cap` bytes, never
/// through a link, and never more than `cap + 1` bytes of it.
fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let m = std::fs::symlink_metadata(path).ok()?;
    if !m.is_file() || caster_io::fsx::is_link(&m) || m.len() > cap {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(cap + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

/// A base run's reading, judged as a run on the subject is ([`judge`]), except that the size of its artifacts does
/// not change whether it passes there.
fn base_reading(job: &ProofJob, item: &str, r: &JobResult, step: &str, n: u32, fingerprint: &str) -> BaseReading {
    let mut r = r.clone();
    if let Some(p) = r.proof.as_mut() {
        p.over_cap = false;
    }
    let pl = Planned {
        item: item.to_string(),
        ..Planned::default()
    };
    let mut it = ReceiptItem::default();
    judge(job, &pl, &r, &mut it);
    BaseReading {
        result: it.result,
        value: it.value,
        note: it.note,
        step: step.to_string(),
        n,
        fingerprint: fingerprint.to_string(),
    }
}

/// Whether a base reading may be cached: a value the engine judged, pass or fail. Anything else is a doubt, run
/// again.
fn cacheable(result: ItemResult) -> bool {
    matches!(result, ItemResult::Pass | ItemResult::Fail)
}

/// The reading on the integration head of fail-to-pass run `pl`, from the cache or from this step's base run. `Err`
/// fails the step without a receipt: a cached reading taken under another fingerprint than this step's.
fn base_of(
    job: &ProofJob,
    step: &str,
    pl: &Planned,
    b: &BasePlan,
    by_n: &BTreeMap<u32, &JobResult>,
    fingerprint: &str,
) -> Result<BaseReading, String> {
    if let Some(c) = &b.cached {
        if c.fingerprint != fingerprint {
            return Err(format!(
                "the cached reading of {} on the integration head {} was taken under another fingerprint (step {}): \
                 the next proof runs it again",
                pl.item,
                sha7(&job.integration),
                c.step
            ));
        }
        return Ok(c.clone());
    }
    let n =
        b.n.ok_or_else(|| format!("{} has no run on the integration head", pl.item))?;
    let r = by_n.get(&n).ok_or_else(|| format!("job item {n} has no result"))?;
    Ok(base_reading(job, &pl.item, r, step, n, fingerprint))
}

/// Judges a fail-to-pass run that passed on the subject by its reading on the integration head: it must fail there.
/// One that passes there fails ("passes without the change"); a reading that is no value off the threshold shows
/// nothing, and the run ends `missing`.
fn fail_on_base(job: &ProofJob, b: &BaseReading, it: &mut ReceiptItem) {
    if it.result != ItemResult::Pass {
        return;
    }
    let at = sha7(&job.integration);
    let value = b.value.map(|v| format!(", value {v}")).unwrap_or_default();
    match b.result {
        ItemResult::Pass => {
            it.result = ItemResult::Fail;
            it.note = format!("passes without the change: it passes on the integration head {at} too{value}");
        }
        ItemResult::Fail => {
            it.note = format!("fails on the integration head {at}{value}, as a fail-to-pass item must");
        }
        other => {
            it.result = ItemResult::Missing;
            let why = if b.note.is_empty() {
                String::new()
            } else {
                format!(": {}", b.note)
            };
            it.note = format!(
                "fail-to-pass not shown: on the integration head {at} it ended {}{why}",
                other.as_str()
            );
        }
    }
}

/// `@ops/proof/base-cache.json`.
pub fn base_cache_path(ops: &Path) -> PathBuf {
    ops.join(BASE_CACHE_DIR).join(BASE_CACHE_FILE)
}

/// The base cache as the file holds it, unchecked: empty when it is missing, not a regular file, over
/// [`BASE_CACHE_MAX_BYTES`], of another version or does not parse.
fn read_base_cache(ops: &Path) -> BaseCache {
    read_capped(&base_cache_path(ops), BASE_CACHE_MAX_BYTES)
        .and_then(|b| serde_json::from_slice::<BaseCache>(&b).ok())
        .filter(|c| c.v == BASE_CACHE_VERSION)
        .unwrap_or_default()
}

/// The cached reading of `item` with `args` under `definition` at `integration` that the engine's records give, the
/// newest first ([`verified`]); `None` sends the run to the integration head again.
fn cached_base(
    ops: &Path,
    cache: &BaseCache,
    item: &str,
    args: &BTreeMap<String, String>,
    definition: &str,
    integration: &str,
) -> Option<BaseReading> {
    cache
        .entries
        .iter()
        .rev()
        .filter(|e| e.item == item && e.args == *args && e.definition == definition && e.integration == integration)
        .find_map(|e| verified(ops, e))
}

/// The reading of cache entry `e` when the engine's own records give it again: the step it names is a done proof
/// step that measured the same integration head; its `job.json`, in the engine's job directory of that step, has the
/// digest the record holds; the job item it names is a base run of the same item and arguments whose definition
/// hashes the same; and its result file, judged again, gives the same reading under the fingerprint that job
/// recorded. Lane code can write all of these (§7.9): the check raises the bar, and anything that does not hold is a
/// miss.
fn verified(ops: &Path, e: &BaseEntry) -> Option<BaseReading> {
    let r = &e.reading;
    if !cacheable(r.result) || !full_sha(&e.integration) || !plain_part(&r.step) {
        return None;
    }
    let rec = caster_state::engine::read_step(ops, &r.step)?;
    if rec.step != r.step || rec.kind != StepKind::Proof || rec.state != StepState::Done {
        return None;
    }
    let pair = rec.proof.as_ref()?;
    if pair.integration != e.integration || pair.receipt.is_empty() {
        return None;
    }
    let dir = caster_state::engine::job_dir(ops, &r.step);
    let spec = jobs::load_spec(&dir, &rec.job.as_ref()?.digest).ok()?;
    let job = spec.proof.as_ref()?;
    if spec.step != r.step || job.integration != e.integration {
        return None;
    }
    let item = (r.n as usize).checked_sub(1).and_then(|i| spec.items.get(i))?;
    let chain = base_chain(&spec, r.n)?;
    if chain.first() != Some(&(e.item.as_str(), &e.args)) || seeded(job, &chain) {
        return None;
    }
    if definition_hash(job, &chain) != e.definition {
        return None;
    }
    let read = |n: u32| -> Option<JobResult> {
        let b = read_capped(&caster_state::engine::job_result_path(&dir, n), RESULT_MAX_BYTES)?;
        serde_json::from_slice::<JobResult>(&b).ok().filter(|x| x.n == n)
    };
    let fingerprint = read(1)?.proof?.fingerprint?;
    let result = read(r.n).filter(|x| x.name == item.name)?;
    let again = base_reading(job, &e.item, &result, &r.step, r.n, &fingerprint_digest(&fingerprint));
    (again == *r).then_some(again)
}

/// After a proof step ended (`engine::proof_ended`), the base cache: a done step adds the pass and fail readings its
/// own base runs took (never a seeded one); a failed one that recorded its fingerprint forgets the cached readings it
/// used that were taken under another, so its next proof runs them again. A cache that cannot be written only costs
/// a run later.
pub(crate) fn after_proof(ops: &Path, rec: &StepRecord, spec: &JobSpec, results: &[JobResult]) {
    let Some(job) = &spec.proof else {
        return;
    };
    let by_n: BTreeMap<u32, &JobResult> = results.iter().map(|r| (r.n, r)).collect();
    let Ok(fingerprint) = recorded_fingerprint(&by_n) else {
        return;
    };
    let digest = fingerprint_digest(&fingerprint);
    let mut cache = read_base_cache(ops);
    let before = cache.clone();
    match rec.state {
        StepState::Done => {
            for pl in &job.runs {
                let Some(b) = pl.base.as_ref().filter(|b| b.cached.is_none()) else {
                    continue;
                };
                let Some(r) = b.n.and_then(|n| by_n.get(&n)) else {
                    continue;
                };
                if base_chain(spec, r.n).is_none_or(|c| seeded(job, &c)) {
                    continue;
                }
                let reading = base_reading(job, &pl.item, r, &rec.step, r.n, &digest);
                if !cacheable(reading.result) {
                    continue;
                }
                let entry = BaseEntry {
                    item: pl.item.clone(),
                    args: pl.args.clone(),
                    definition: b.definition.clone(),
                    integration: job.integration.clone(),
                    reading,
                };
                cache.entries.retain(|e| !e.same_key(&entry));
                cache.entries.push(entry);
            }
        }
        StepState::Failed => {
            for pl in &job.runs {
                let Some((b, c)) = pl.base.as_ref().and_then(|b| b.cached.as_ref().map(|c| (b, c))) else {
                    continue;
                };
                if c.fingerprint == digest {
                    continue;
                }
                cache.entries.retain(|e| {
                    !(e.item == pl.item
                        && e.args == pl.args
                        && e.definition == b.definition
                        && e.integration == job.integration
                        && e.reading.step == c.step)
                });
            }
        }
        _ => return,
    }
    if cache == before {
        return;
    }
    let over = cache.entries.len().saturating_sub(BASE_CACHE_MAX);
    cache.entries.drain(..over);
    cache.v = BASE_CACHE_VERSION;
    let dir = ops.join(BASE_CACHE_DIR);
    if std::fs::create_dir_all(&dir).is_ok() && caster_io::fsx::real_dir(&dir) {
        let _ = caster_io::opsfs::write_json(&base_cache_path(ops), &cache);
    }
}

// ───────────────────────────── the kill table (§7.6)

/// The files of one kill table case, gathered from the subject's tree.
#[derive(Debug, Default)]
struct Case {
    against: String,
    files: Vec<(String, String)>,
    /// Why it cannot be given to a judge: a link or a submodule in it, or a path no file system takes as written.
    bad: Option<String>,
}

impl Case {
    fn new(against: String) -> Self {
        Self {
            against,
            ..Self::default()
        }
    }

    /// Adds the subject's entry `f` at `rel` under `{from}`.
    fn add(&mut self, f: &caster_io::gitx::TreeFile, rel: &str) {
        if !matches!(f.mode.as_str(), "100644" | "100755") {
            self.bad
                .get_or_insert_with(|| format!("{} is a link or a submodule, which no judge is given", f.path));
        } else if !caster_formats::rubric::golden_ok(rel) {
            self.bad
                .get_or_insert_with(|| format!("{} is no path every file system takes as written", f.path));
        } else {
            self.files.push((f.path.clone(), rel.to_string()));
        }
    }
}

/// Whether a judge reads another item's artifacts: `{from}` in its `args` and a `from` named.
fn reads_from(d: &ExamItem) -> bool {
    !d.from.trim().is_empty()
        && caster_formats::exam::placeholders(&d.args)
            .is_ok_and(|ps| ps.contains(&caster_formats::exam::Placeholder::From))
}

/// Whether `dir`, a directory under `golden/`, holds goldens of the item `source`: `<source>` or `<source>@<name>`.
fn of_source(dir: &str, source: &str) -> bool {
    !source.is_empty() && (dir == source || dir.strip_prefix(source).is_some_and(|r| r.starts_with('@')))
}

/// Whether an item takes rows: an armed judge.
fn armed_judge(d: &ExamItem) -> bool {
    d.kind == Some(ExamItemKind::Judge) && caster_flow::proof::not_armed(d).is_none()
}

/// The kill table of the slice whose lane head is `lane_head` (§7.6, module docs): for each specialist directory its
/// diff changes exam data under ([`caster_state::proof::kill_table_dir`]), the candidate exam at `subject` and its
/// rows, from the subject's goldens, known-bads and mutant specs; each mutant's operator found at the integration head
/// and its parameters drawn from OS randomness now. A row that cannot run is recorded with why.
fn plan_kill(
    git: &caster_io::gitx::Git,
    view: &ProofView,
    subject: &str,
    lane_head: &str,
) -> Result<KillPlan, CasterError> {
    let mut dirs: Vec<String> = Vec::new();
    for p in git.slice_paths(&view.integration, lane_head)? {
        if let Some(d) = caster_state::proof::kill_table_dir(&p) {
            let id = view
                .exams
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&d))
                .cloned()
                .unwrap_or(d);
            if !dirs.contains(&id) {
                dirs.push(id);
            }
        }
    }
    dirs.sort();
    let tree = git.tree_files(subject)?;
    let mut plan = KillPlan::default();
    for id in &dirs {
        if !plain_part(id) {
            plan.rows.push(KillCase {
                against: format!("specialists/{id}"),
                note: "the specialist's directory is no plain name".into(),
                ..KillCase::default()
            });
            continue;
        }
        plan_specialist(git, view, subject, id, &tree, &mut plan)?;
    }
    // Each judge's `threshold_from` bound, read at the integration head, as the selection's are.
    let at = sha7(&view.integration);
    let mut unread: BTreeMap<String, String> = BTreeMap::new();
    for (name, d) in &plan.items {
        let Some(f) = &d.threshold_from else { continue };
        let bound = match git.show_file(&view.integration, &f.path) {
            Ok(Some(text)) => caster_state::proof::threshold_value(&f.path, &text, &f.key),
            Ok(None) => Err(format!("{} is not a file at {at}", f.path)),
            Err(e) => Err(format!("{}: {}", e.code.as_str(), e.message)),
        };
        match bound {
            Ok(b) => {
                plan.bounds.insert(name.clone(), b);
            }
            Err(why) => {
                unread.insert(name.clone(), why);
            }
        }
    }
    for row in plan.rows.iter_mut().filter(|r| r.note.is_empty()) {
        if let Some(why) = unread.get(&row.item) {
            row.note = format!("its threshold_from does not read: {why}");
        }
    }
    Ok(plan)
}

/// The rows of specialist `id` (module docs): each armed judge of its candidate exam that reads `{from}` against each
/// golden directory of its source item (`golden/<from>` or `golden/<from>@...`) and each known-bad of its own
/// (`known-bad/<item>/<name>`, a file or a directory), and each mutant spec of an armed judge, made from a golden of
/// its source item. Rows that cannot run, recorded with why: a known-bad or a spec of an armed judge that reads no
/// `{from}`, a spec whose golden is not its source item's, and a known-bad or a spec that names no item of the
/// candidate exam or the rubric. An item that is no armed judge takes no row: an exam change that arms it runs the
/// table again, and the static ratchet refuses one that disarms it.
fn plan_specialist(
    git: &caster_io::gitx::Git,
    view: &ProofView,
    subject: &str,
    id: &str,
    tree: &[caster_io::gitx::TreeFile],
    plan: &mut KillPlan,
) -> Result<(), CasterError> {
    let proof = format!("specialists/{id}/proof/");
    let exam_file = caster_formats::exam::exam_path(id);
    let Some(entry) = tree.iter().find(|f| f.path == exam_file) else {
        return Ok(());
    };
    plan.exams.push(exam_file.clone());
    let read = |path: &str, entry: &caster_io::gitx::TreeFile| -> Result<Result<String, String>, CasterError> {
        if !matches!(entry.mode.as_str(), "100644" | "100755") {
            return Ok(Err("is not a regular file".into()));
        }
        Ok(match git.show_file(subject, path)? {
            Some(t) if t.len() as u64 <= caster_formats::exam::EXAM_MAX_BYTES => Ok(t),
            Some(_) => Err(format!("is over {} bytes", caster_formats::exam::EXAM_MAX_BYTES)),
            None => Err("cannot be read".into()),
        })
    };
    let refused = |against: &str, why: String| KillCase {
        against: against.to_string(),
        note: why,
        ..KillCase::default()
    };
    let exam = match read(&exam_file, entry)?
        .and_then(|t| caster_formats::exam::parse(&t).map_err(|e| format!("does not parse: {e}")))
    {
        Ok(exam) => exam,
        Err(why) => {
            plan.rows.push(refused(&exam_file, format!("the candidate exam {why}")));
            return Ok(());
        }
    };
    // The subject's goldens, by directory under `golden/`, and its known-bads, by item then case.
    let mut golden: BTreeMap<String, Case> = BTreeMap::new();
    let mut known: BTreeMap<String, BTreeMap<String, Case>> = BTreeMap::new();
    for f in tree {
        let Some(rest) = f.path.strip_prefix(&proof) else {
            continue;
        };
        if let Some((dir, rel)) = rest.strip_prefix("golden/").and_then(|r| r.split_once('/')) {
            golden
                .entry(dir.to_string())
                .or_insert_with(|| Case::new(format!("golden/{dir}")))
                .add(f, rel);
        } else if let Some((item, inner)) = rest.strip_prefix("known-bad/").and_then(|r| r.split_once('/')) {
            let (name, rel) = inner.split_once('/').unwrap_or((inner, inner));
            known
                .entry(item.to_string())
                .or_default()
                .entry(name.to_string())
                .or_insert_with(|| Case::new(format!("known-bad/{item}/{name}")))
                .add(f, rel);
        }
    }
    // A known-bad or a mutant spec names an item of the candidate exam or of the rubric (whose own are the reviewer's,
    // with no row): one that names neither, a typo or another spelling, is a row that does not hold, so nothing the
    // slice adds is left unjudged without a word.
    let rubric: Vec<String> = match tree.iter().find(|f| f.path == caster_formats::rubric::rubric_path(id)) {
        Some(entry) => read(&entry.path, entry)?
            .ok()
            .and_then(|t| caster_formats::rubric::parse(&t).ok())
            .map(|r| r.item.into_iter().map(|i| i.id).collect())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let named = |item: &str| exam.items.contains_key(item) || rubric.iter().any(|r| r == item);
    for (item, cases) in known.iter().filter(|(item, _)| !named(item)) {
        for c in cases.values() {
            plan.rows.push(refused(
                &c.against,
                format!("{item} is no item of the candidate exam or the rubric"),
            ));
        }
    }
    let row = |plan: &mut KillPlan, item: &str, d: &ExamItem, c: &Case, expect: KillExpect| {
        plan.items.insert(item.to_string(), d.clone());
        plan.rows.push(KillCase {
            item: item.to_string(),
            against: c.against.clone(),
            expect,
            args: first_scene(d),
            files: c.files.clone(),
            note: c.bad.clone().unwrap_or_default(),
            ..KillCase::default()
        });
    };
    for (name, d) in exam.items.iter().filter(|(_, d)| armed_judge(d)) {
        let bads: Vec<&Case> = known.get(name).map(|k| k.values().collect()).unwrap_or_default();
        if !reads_from(d) {
            for c in bads {
                plan.rows.push(refused(
                    &c.against,
                    format!("{name} reads no {{from}}: no known-bad can be given to it"),
                ));
            }
            continue;
        }
        let source = d.from.trim();
        for (_, c) in golden.iter().filter(|(dir, _)| of_source(dir, source)) {
            row(plan, name, d, c, KillExpect::Pass);
        }
        for c in bads {
            row(plan, name, d, c, KillExpect::Fail);
        }
    }
    // The mutant specs: each makes a mutant of its golden, in a copy of the golden's directory, which its item fails.
    let specs_file = caster_formats::exam::mutants_path(id);
    let Some(entry) = tree.iter().find(|f| f.path == specs_file) else {
        return Ok(());
    };
    let specs = match read(&specs_file, entry)?
        .and_then(|t| caster_formats::exam::parse_mutants(&t).map_err(|e| format!("do not parse: {e}")))
    {
        Ok(specs) => specs,
        Err(why) => {
            plan.rows.push(refused(&specs_file, format!("the mutant specs {why}")));
            return Ok(());
        }
    };
    let operators = operators(git, &view.integration)?;
    for (k, m) in specs.mutant.iter().enumerate() {
        let against = format!("mutants.toml#{}", k + 1);
        if !named(&m.item) {
            plan.rows.push(refused(
                &against,
                format!("{} is no item of the candidate exam or the rubric", m.item),
            ));
            continue;
        }
        let Some(d) = exam.items.get(&m.item).filter(|d| armed_judge(d)) else {
            continue;
        };
        if !reads_from(d) {
            plan.rows.push(refused(
                &against,
                format!("{} reads no {{from}}: no mutant can be given to it", m.item),
            ));
            continue;
        }
        // The mutant starts from a golden of the judge's source item, so it fails for what the operator did, not
        // for being another item's artifacts.
        let source = d.from.trim();
        let of_its_source = m
            .golden
            .strip_prefix("golden/")
            .and_then(|r| r.split_once('/'))
            .is_some_and(|(dir, _)| of_source(dir, source));
        if !of_its_source {
            plan.rows.push(refused(
                &against,
                format!(
                    "its golden {} is not one of {source}'s (golden/{source}/ or golden/{source}@<name>/)",
                    m.golden
                ),
            ));
            continue;
        }
        let (dir, replaces) = m.golden.rsplit_once('/').unwrap_or(("", m.golden.as_str()));
        let mut c = Case::new(against.clone());
        let within = format!("{proof}{dir}/");
        for f in tree.iter().filter(|f| !dir.is_empty() && f.path.starts_with(&within)) {
            c.add(f, &f.path[within.len()..]);
        }
        let golden_path = format!("{proof}{}", m.golden);
        let mut note = c.bad.clone().unwrap_or_default();
        if !c.files.iter().any(|(p, _)| *p == golden_path) {
            note = format!("its golden {} is not a file at the subject", m.golden);
        }
        let operator = match operator_of(&operators, &m.op) {
            Ok(op) => op,
            Err(why) => {
                if note.is_empty() {
                    note = format!("{why} at the integration head {}", sha7(&view.integration));
                }
                String::new()
            }
        };
        let mut params = BTreeMap::new();
        for (name, range) in &m.params {
            params.insert(name.clone(), draw_param(range)?);
        }
        plan.items.insert(m.item.clone(), d.clone());
        plan.rows.push(KillCase {
            item: m.item.clone(),
            against,
            expect: KillExpect::Fail,
            args: first_scene(d),
            files: c.files,
            mutant: Some(MutantPlan {
                operator,
                op: m.op.clone(),
                golden: m.golden.clone(),
                replaces: replaces.to_string(),
                params,
            }),
            n: None,
            note,
        });
    }
    Ok(())
}

/// The regular files directly under [`MUTATE_DIR`] at the integration head `rev`.
fn operators(git: &caster_io::gitx::Git, rev: &str) -> Result<Vec<String>, CasterError> {
    Ok(git
        .children(rev, MUTATE_DIR)?
        .into_iter()
        .filter(|f| matches!(f.mode.as_str(), "100644" | "100755"))
        .map(|f| f.path)
        .collect())
}

/// The operator `op` among `operators`: `<MUTATE_DIR>/<op><ext>` for exactly one instrument extension.
fn operator_of(operators: &[String], op: &str) -> Result<String, String> {
    let found: Vec<&String> = caster_state::proof::INSTRUMENT_EXTENSIONS
        .iter()
        .map(|ext| format!("{MUTATE_DIR}/{op}{ext}"))
        .filter_map(|want| operators.iter().find(|p| **p == want))
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("no operator {MUTATE_DIR}/{op}.<py|ps1|sh|exe>")),
        _ => Err(format!("more than one operator {MUTATE_DIR}/{op}.*")),
    }
}

/// One parameter's value drawn from OS randomness (`caster_adopt::try_nonce`) inside `range`, both ends included: an
/// integer for an integer range, a number for a number range, written as the operator gets it (no exponent).
fn draw_param(range: &MutantRange) -> Result<String, CasterError> {
    let nonce = caster_adopt::try_nonce()?;
    let r = u64::from_str_radix(nonce.get(..16).unwrap_or_default(), 16)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the drawn parameter does not read"))?;
    match range {
        MutantRange::Int([a, b]) => {
            let span = u128::try_from(i128::from(*b) - i128::from(*a) + 1).unwrap_or(1).max(1);
            let off = i128::try_from(u128::from(r) % span).unwrap_or(0);
            Ok((i128::from(*a) + off).to_string())
        }
        MutantRange::Float([a, b]) => {
            // 53 random bits, a fraction in [0, 1].
            let t = (r >> 11) as f64 / ((1u64 << 53) - 1) as f64;
            Ok(format!("{}", (a + (b - a) * t).clamp(*a, *b)))
        }
        _ => Err(CasterError::new(
            ErrorCode::Usage,
            "a mutant parameter's range is of a kind this engine does not draw",
        )),
    }
}

/// Whether `bytes` are a Git LFS pointer: a spec line, then an `oid sha256:` line. A kill table judges no pointer
/// (a known-bad still a pointer would fail its judge for the wrong reason).
fn lfs_pointer(bytes: &[u8]) -> bool {
    if bytes.len() > LFS_POINTER_MAX {
        return false;
    }
    let text = String::from_utf8_lossy(bytes);
    [
        "version https://git-lfs.github.com/spec/",
        "version https://hawser.github.com/spec/",
    ]
    .iter()
    .any(|h| text.starts_with(h))
        && text.lines().any(|l| l.starts_with("oid sha256:"))
}

/// `dir` removed (a link itself, never what it names) and made again, empty.
fn fresh(dir: &Path) -> Result<(), CasterError> {
    if let Ok(m) = std::fs::symlink_metadata(dir) {
        let gone = if m.is_dir() && !caster_io::fsx::is_link(&m) {
            std::fs::remove_dir_all(dir)
        } else {
            std::fs::remove_file(dir).or_else(|_| std::fs::remove_dir(dir))
        };
        gone.map_err(|e| io_err("remove", dir, &e))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| io_err("create", dir, &e))
}

/// A kill table row's run (job item `n`, the plan's row `row`; module docs): its `{from}` made fresh in
/// `<worktrees>/.proof/tmp/<step>/.case-<n>/` from the subject's blobs, the proof tree prepared for its judge at the
/// subject (the instruments and the operators restored from the integration head), the mutant made there for a mutant
/// row, then the judge run. Nothing is kept as evidence. A case that cannot be made is the run's `missing`, with why.
#[allow(clippy::too_many_arguments)]
fn run_kill_row(
    dir: &Path,
    spec: &JobSpec,
    job: &ProofJob,
    n: u32,
    item: &JobItem,
    run: &ProofRun,
    row: u32,
    ctx: &Ctx,
    trees: &ProofTrees,
) -> Result<ProofResult, CasterError> {
    let mismatch = || {
        CasterError::new(
            ErrorCode::Usage,
            format!("job.json plans no kill row {row} for job item {n}"),
        )
    };
    let kill = job.kill.as_ref().ok_or_else(mismatch)?;
    let case = kill.rows.get(row as usize).ok_or_else(mismatch)?;
    if case.n != Some(n) || case.item != run.item || case.args != run.args {
        return Err(mismatch());
    }
    let def = kill.items.get(&case.item).ok_or_else(mismatch)?;
    let missing = |why: String| {
        Ok(ProofResult {
            why,
            ..ProofResult::default()
        })
    };
    let main_root = Path::new(&job.main_root);
    let git = caster_io::gitx::Git::open_with(main_root, caster_state::paths::git_env(&ctx.env))?;
    let tmp = Path::new(&job.worktrees)
        .join(caster_flow::proof::PROOF_DIR)
        .join(caster_flow::proof::TMP_DIR)
        .join(&spec.step);
    let from = tmp.join(format!(".case-{n}"));
    fresh(&from)?;
    let cap = u64::from(job.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    let mut total = 0u64;
    for (path, rel) in &case.files {
        if !caster_formats::rubric::golden_ok(rel) {
            return missing(format!("{path} is no path every file system takes as written"));
        }
        let Some(bytes) = git.show_bytes(&job.subject, path)? else {
            return missing(format!("{path} is not a file at the subject"));
        };
        if lfs_pointer(&bytes) {
            return missing(format!(
                "{path} is still a Git LFS pointer: the kill table judges no pointer"
            ));
        }
        total += bytes.len() as u64;
        if total > cap {
            return missing(format!(
                "its files are over the {} MB evidence cap",
                job.proof.evidence_cap_mb
            ));
        }
        let to = from.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("create", parent, &e))?;
        }
        // Never over another file of the case: two paths this file system reads as one (case, a trailing dot) would
        // give the judge other files than the commit holds.
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
            .and_then(|mut f| std::io::Write::write_all(&mut f, &bytes));
        match made {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return missing(format!(
                    "{path} is another file of the case as this file system reads it"
                ));
            }
            Err(e) => return Err(io_err("write", &to, &e)),
        }
    }
    let pair = [(case.item.as_str(), def)];
    let harness = Harness {
        integration: &job.integration,
        proof: &job.proof,
        items: &pair,
    };
    let prepared = trees.prepare(ProofTree::Headless, &job.subject, &harness)?;
    // The operator and the judge share the row's one timeout, as the job's watchdog counts one per item.
    let budget = Duration::from_secs(item.timeout_secs);
    let began = std::time::Instant::now();
    if let Some(m) = &case.mutant {
        // The golden moves out of `{from}` to the operator's input; the mutant takes its place.
        let golden = from.join(&m.replaces);
        let input_dir = tmp.join(format!(".golden-{n}"));
        fresh(&input_dir)?;
        let input = input_dir.join(
            Path::new(&m.replaces)
                .file_name()
                .map_or_else(|| "golden".into(), std::ffi::OsStr::to_os_string),
        );
        std::fs::copy(&golden, &input).map_err(|e| io_err("copy", &golden, &e))?;
        std::fs::remove_file(&golden).map_err(|e| io_err("remove", &golden, &e))?;
        let name = format!("mutate-{n}");
        let call = OperatorCall {
            step: &spec.step,
            name: &name,
            operator: &m.operator,
            input: &input,
            output: &golden,
            params: &m.params,
            timeout: budget,
        };
        let made = trees.run_operator_noting(&prepared, &harness, &call, &mut |pid| jobs::note_running(dir, n, pid));
        jobs::clear_running(dir);
        let why = match made? {
            OperatorEnd::Made => None,
            OperatorEnd::TimedOut => Some(format!("killed at its timeout, {} minutes", item.timeout_secs / 60)),
            OperatorEnd::Crashed(how) => Some(how),
            OperatorEnd::Missing(why) => Some(why),
            _ => Some("it ended in a way this engine does not read".into()),
        };
        if let Some(why) = why {
            return missing(format!("the operator {} made no mutant: {why}", m.operator));
        }
    }
    let timeout = budget.saturating_sub(began.elapsed());
    if timeout.is_zero() {
        return missing("the operator took the row's whole timeout".into());
    }
    let call = ItemCall {
        step: &spec.step,
        name: &case.item,
        values: &case.args,
        from: Some(&from),
        seed: job.seed,
        timeout,
    };
    let ran = trees.run_item_noting(&prepared, &harness, &call, &mut |pid| jobs::note_running(dir, n, pid));
    jobs::clear_running(dir);
    Ok(ended(&ran?.end, item.timeout_secs))
}

/// A kill row's run judged by the engine against the candidate definition `def` (`bound` its `threshold_from`
/// value): its result, its value and the words.
fn kill_judge(def: Option<&ExamItem>, bound: Option<f64>, r: &JobResult) -> (ItemResult, Option<f64>, String) {
    if let Some(e) = &r.error {
        return (ItemResult::Missing, None, e.clone());
    }
    let Some(p) = &r.proof else {
        return (ItemResult::Missing, None, "its run recorded no proof result".into());
    };
    match p.end {
        RunEnd::Value => match (p.value, def) {
            (Some(v), Some(def)) => match caster_state::proof::meets(def, v, bound) {
                Ok((true, how)) => (ItemResult::Pass, Some(v), how),
                Ok((false, how)) => (ItemResult::Fail, Some(v), how),
                Err(why) => (
                    ItemResult::Missing,
                    Some(v),
                    format!("its value cannot be judged: {why}"),
                ),
            },
            _ => (
                ItemResult::Missing,
                p.value,
                "its value or its definition is missing".into(),
            ),
        },
        RunEnd::NotArmed => (ItemResult::NotArmed, None, p.why.clone()),
        RunEnd::Timeout => (ItemResult::Timeout, None, p.why.clone()),
        RunEnd::Crash => (ItemResult::Crash, None, p.why.clone()),
        _ => (ItemResult::Missing, None, p.why.clone()),
    }
}

/// The kill table of proof step `rec` from its job's `spec` and `results` (module docs), and the lines of the step's
/// result; `None` when the job ran none. A row holds when a golden passed, or a known-bad or a mutant failed by a value
/// off its threshold; anything else shows nothing.
pub(crate) fn kill_table(rec: &StepRecord, spec: &JobSpec, results: &[JobResult]) -> Option<(KillTable, Vec<String>)> {
    let job = spec.proof.as_ref()?;
    let kill = job.kill.as_ref()?;
    let by_n: BTreeMap<u32, &JobResult> = results.iter().map(|r| (r.n, r)).collect();
    let mut t = KillTable::default();
    t.id = job.slice.clone();
    t.step = rec.step.clone();
    t.lane_head = job.lane_head.clone();
    t.integration = job.integration.clone();
    t.subject = job.subject.clone();
    t.exam = kill.exams.clone();
    for case in &kill.rows {
        let mut row = KillRow::default();
        row.item = case.item.clone();
        row.against = case.against.clone();
        row.expect = case.expect;
        match case.n.map(|n| (n, by_n.get(&n))) {
            None => row.note = case.note.clone(),
            Some((n, None)) => row.note = format!("job item {n} has no result"),
            Some((_, Some(r))) => {
                let def = kill.items.get(&case.item);
                let (result, value, how) = kill_judge(def, kill.bounds.get(&case.item).copied(), r);
                row.value = value;
                let how = if how.is_empty() {
                    String::new()
                } else {
                    format!(": {how}")
                };
                match (case.expect, result) {
                    (KillExpect::Pass, ItemResult::Pass) | (KillExpect::Fail, ItemResult::Fail) => row.ok = true,
                    (KillExpect::Fail, ItemResult::Pass) => row.note = format!("not killed: it passes{how}"),
                    (KillExpect::Pass, ItemResult::Fail) => row.note = format!("the golden fails{how}"),
                    (_, other) => row.note = format!("shows nothing: it ended {}{how}", other.as_str()),
                }
            }
        }
        if let Some(m) = &case.mutant {
            let mut d = MutantDraw::default();
            d.against = case.against.clone();
            d.item = case.item.clone();
            d.op = m.op.clone();
            d.golden = m.golden.clone();
            d.values = m.params.clone();
            t.params.push(d);
        }
        t.rows.push(row);
    }
    let held = t.rows.iter().filter(|r| r.ok).count();
    let mut lines = vec![format!("kill table: {held} of {} rows hold", t.rows.len())];
    for r in t.rows.iter().filter(|r| !r.ok) {
        let who = if r.item.is_empty() {
            "the table"
        } else {
            r.item.as_str()
        };
        lines.push(format!(
            "{who} against {} (must {}): {}",
            r.against,
            r.expect.as_str(),
            r.note
        ));
    }
    Some((t, lines))
}

/// What a proof step records: its receipt and the receipt's lines, unless the job ran only a kill table (nothing
/// selected), and its kill table with its lines, when it ran one.
pub(crate) type Records = (Option<(Receipt, Vec<String>)>, Option<(KillTable, Vec<String>)>);

/// What proof step `rec` records from its job's `spec` and `results` ([`Records`]). `Err` as [`receipt`]'s.
pub(crate) fn records(rec: &StepRecord, spec: &JobSpec, results: &[JobResult]) -> Result<Records, String> {
    let job = spec.proof.as_ref().ok_or("the step's job is no proof job")?;
    let receipt = if job.runs.is_empty() && job.kill.is_some() {
        None
    } else {
        Some(receipt(rec, spec, results)?)
    };
    Ok((receipt, kill_table(rec, spec, results)))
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
            base: None,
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
    fn proof_fail_to_pass_needs_a_failing_value_on_the_integration_head() {
        let mut job = ProofJob {
            slice: "G1-S1".into(),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            covered: true,
            ..ProofJob::default()
        };
        let names = ["a.same", "a.fixed", "a.crash", "a.slow", "a.cached", "a.broken"];
        for name in names {
            job.items.insert(name.into(), item(Some(2.0)));
        }
        let fp = Fingerprint::default();
        let digest = fingerprint_digest(&fp);
        let on_base = |n: u32| BasePlan {
            definition: "d".into(),
            n: Some(n),
            cached: None,
        };
        let cached = |fingerprint: &str| BasePlan {
            definition: "d".into(),
            n: None,
            cached: Some(BaseReading {
                result: ItemResult::Fail,
                value: Some(1.0),
                note: "score 1, at least 2".into(),
                step: "20260101-0001-proof-G1-S2".into(),
                n: 2,
                fingerprint: fingerprint.into(),
            }),
        };
        // Lane runs 2-7; base runs 8-12.
        let mut runs: Vec<Planned> = names
            .iter()
            .zip(2..)
            .map(|(name, n)| planned(name, Some(n), ItemResult::Missing, ""))
            .collect();
        for (pl, base) in runs.iter_mut().zip([
            on_base(8),
            on_base(9),
            on_base(10),
            on_base(11),
            cached(&digest),
            on_base(12),
        ]) {
            pl.base = Some(base);
        }
        job.runs = runs;
        let mut first = ran(1, RunEnd::Missing, None, "");
        first.proof.as_mut().unwrap().fingerprint = Some(fp);
        let mut results = vec![first];
        for n in 2..=6 {
            results.push(ran(n, RunEnd::Value, Some(3.0), ""));
        }
        results.push(ran(7, RunEnd::Value, Some(1.0), ""));
        results.push(ran(8, RunEnd::Value, Some(2.5), ""));
        results.push(ran(9, RunEnd::Value, Some(1.0), ""));
        results.push(ran(10, RunEnd::Crash, None, "exit 3"));
        results.push(ran(11, RunEnd::Timeout, None, "killed at its timeout, 30 minutes"));
        results.push(ran(12, RunEnd::Value, Some(2.5), ""));
        let spec = JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        let mut rec = StepRecord::default();
        rec.step = "20260101-0002-proof-G1-S1".into();
        let (r, _) = receipt(&rec, &spec, &results).unwrap();
        let got: Vec<(&str, ItemResult)> = r.items.iter().map(|i| (i.item.as_str(), i.result)).collect();
        assert_eq!(
            got,
            [
                ("a.same", ItemResult::Fail),
                ("a.fixed", ItemResult::Pass),
                ("a.crash", ItemResult::Missing),
                ("a.slow", ItemResult::Missing),
                ("a.cached", ItemResult::Pass),
                ("a.broken", ItemResult::Fail),
            ]
        );
        assert_eq!(
            r.items[0].note,
            "passes without the change: it passes on the integration head aaaaaaa too, value 2.5"
        );
        assert_eq!(
            r.items[1].note,
            "fails on the integration head aaaaaaa, value 1, as a fail-to-pass item must"
        );
        assert_eq!(
            r.items[2].note,
            "fail-to-pass not shown: on the integration head aaaaaaa it ended crash: exit 3"
        );
        assert_eq!(
            r.items[5].note, "score 1, at least 2",
            "a run failing on the subject keeps its own why"
        );
        assert_eq!(r.label, ReceiptLabel::Failed);

        // A cached reading taken under another fingerprint is no receipt: the step fails.
        job.runs[4].base = Some(cached(&"f".repeat(64)));
        let spec = JobSpec {
            proof: Some(job),
            ..JobSpec::default()
        };
        let why = receipt(&rec, &spec, &results).unwrap_err();
        assert!(why.contains("under another fingerprint"), "{why}");
    }

    /// A file's text with `from` replaced by `to` (once, and it must be there).
    fn rewrite(path: &Path, from: &str, to: &str) {
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.contains(from), "{} lacks {from}", path.display());
        std::fs::write(path, text.replacen(from, to, 1)).unwrap();
    }

    #[test]
    fn proof_base_cache_entry_counts_only_with_the_engine_records() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let step = "20260101-0003-proof-G1-S1";
        let abs = slash(tmp.path());
        // A done proof step whose job ran a judge and its source on the integration head (items 2 and 3).
        let mut job = ProofJob {
            slice: "G1-S1".into(),
            main_root: abs.clone(),
            worktrees: abs.clone(),
            ops: slash(&ops),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            ..ProofJob::default()
        };
        job.items.insert("a.shot".into(), item(Some(2.0)));
        job.items.insert("a.judge".into(), item(Some(2.0)));
        let base_run = |name: &str, from| JobItem {
            name: format!("{name}@base"),
            timeout_secs: 60,
            run: Some(ProofRun {
                item: name.into(),
                from,
                base: true,
                ..ProofRun::default()
            }),
            ..JobItem::default()
        };
        let task = JobTask {
            step: step.into(),
            kind: StepKind::Proof,
            slice: Some("G1-S1".into()),
            items: vec![
                JobItem {
                    name: FINGERPRINT_ITEM.into(),
                    timeout_secs: 60,
                    run: Some(ProofRun::default()),
                    ..JobItem::default()
                },
                base_run("a.shot", None),
                base_run("a.judge", Some(2)),
            ],
            keep_going: true,
            proof: Some(job.clone()),
        };
        let (sj, _) = jobs::create(&ops, &task, Utc::now()).unwrap();
        // A judge reads a source on its own commit only.
        let mut mixed = task.clone();
        mixed.items[2].run.as_mut().unwrap().base = false;
        let e = jobs::planned(&ops, &mixed).unwrap_err();
        assert!(e.message.contains("its source runs on another commit"), "{e:?}");
        let mut rec = StepRecord::default();
        rec.step = step.into();
        rec.kind = StepKind::Proof;
        rec.state = StepState::Done;
        rec.slice = Some("G1-S1".into());
        let mut pair = StepProof::default();
        pair.integration = job.integration.clone();
        pair.lane_head = job.lane_head.clone();
        pair.receipt = "d".repeat(64);
        rec.proof = Some(pair);
        rec.job = Some(sj);
        crate::store::write_step(&ops, &rec).unwrap();
        let dir = caster_state::engine::job_dir(&ops, step);
        std::fs::create_dir_all(dir.join(caster_state::engine::JOB_RESULTS_DIR)).unwrap();
        let mut fp = ran(1, RunEnd::Missing, None, "");
        fp.name = FINGERPRINT_ITEM.into();
        fp.proof.as_mut().unwrap().fingerprint = Some(Fingerprint::default());
        let mut shot = ran(2, RunEnd::Value, Some(3.0), "");
        shot.name = "a.shot@base".into();
        let mut judged = ran(3, RunEnd::Value, Some(1.0), "");
        judged.name = "a.judge@base".into();
        for r in [&fp, &shot, &judged] {
            let path = caster_state::engine::job_result_path(&dir, r.n);
            std::fs::write(path, serde_json::to_vec(r).unwrap()).unwrap();
        }
        let none = BTreeMap::new();
        let digest = fingerprint_digest(&Fingerprint::default());
        let entry = BaseEntry {
            item: "a.judge".into(),
            args: BTreeMap::new(),
            definition: definition_hash(&job, &[("a.judge", &none), ("a.shot", &none)]),
            integration: job.integration.clone(),
            reading: base_reading(&job, "a.judge", &judged, step, 3, &digest),
        };
        assert_eq!(entry.reading.result, ItemResult::Fail);
        assert_eq!(
            verified(&ops, &entry),
            Some(entry.reading.clone()),
            "the records give it"
        );

        // Each part of the entry that the records do not give is a miss.
        let forged: Vec<(&str, BaseEntry)> = vec![
            ("a forged result", {
                let mut e = entry.clone();
                e.reading.result = ItemResult::Pass;
                e
            }),
            ("another value", {
                let mut e = entry.clone();
                e.reading.value = Some(0.5);
                e
            }),
            ("a step that is not the job's", {
                let mut e = entry.clone();
                e.reading.step = "20260101-0004-proof-G1-S1".into();
                e
            }),
            ("a path for a step", {
                let mut e = entry.clone();
                e.reading.step = "../x".into();
                e
            }),
            ("the source's item number", {
                let mut e = entry.clone();
                e.reading.n = 2;
                e
            }),
            ("another integration head", {
                let mut e = entry.clone();
                e.integration = "e".repeat(40);
                e
            }),
            ("another definition", {
                let mut e = entry.clone();
                e.definition = definition_hash(&job, &[("a.judge", &none)]);
                e
            }),
            ("another fingerprint", {
                let mut e = entry.clone();
                e.reading.fingerprint = "f".repeat(64);
                e
            }),
        ];
        for (what, e) in &forged {
            assert_eq!(verified(&ops, e), None, "{what}");
        }
        // Each record that does not hold is a miss, until it holds again.
        let record = caster_state::engine::step_path(&ops, step);
        let job_file = dir.join(caster_state::engine::JOB_FILE);
        let result = caster_state::engine::job_result_path(&dir, 3);
        let first = caster_state::engine::job_result_path(&dir, 1);
        for (what, path, from, to) in [
            ("a step not done", &record, "\"done\"", "\"failed\""),
            (
                "a step of another integration head",
                &record,
                &"a".repeat(40) as &str,
                &"e".repeat(40) as &str,
            ),
            ("a changed job.json", &job_file, "\"a.judge\"", "\"a.judgf\""),
            ("a result file that changed", &result, "1.0", "2.5"),
            ("a fingerprint that changed", &first, "\"os\":\"\"", "\"os\":\"x\""),
        ] {
            rewrite(path, from, to);
            assert_eq!(verified(&ops, &entry), None, "{what}");
            rewrite(path, to, from);
            assert!(verified(&ops, &entry).is_some(), "{what}, restored");
        }
        std::fs::write(&result, vec![b' '; RESULT_MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(verified(&ops, &entry), None, "a result file over the cap");
        std::fs::write(&result, serde_json::to_vec(&judged).unwrap()).unwrap();

        // The cache file: read capped, looked up newest first, and checked.
        let cache = BaseCache {
            v: BASE_CACHE_VERSION,
            entries: vec![entry.clone(), forged[0].1.clone()],
        };
        std::fs::create_dir_all(ops.join(BASE_CACHE_DIR)).unwrap();
        let path = base_cache_path(&ops);
        std::fs::write(&path, serde_json::to_vec(&cache).unwrap()).unwrap();
        let read = read_base_cache(&ops);
        assert_eq!(read, cache);
        let got = cached_base(&ops, &read, "a.judge", &none, &entry.definition, &job.integration);
        assert_eq!(
            got,
            Some(entry.reading.clone()),
            "the forged newer entry is passed over"
        );
        std::fs::write(&path, vec![b' '; BASE_CACHE_MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(
            read_base_cache(&ops),
            BaseCache::default(),
            "a cache over the cap reads empty"
        );

        // A done step adds its own base readings; a failed one forgets those it used under another fingerprint.
        std::fs::remove_file(&path).unwrap();
        job.runs = vec![Planned {
            item: "a.judge".into(),
            n: Some(4),
            base: Some(BasePlan {
                definition: entry.definition.clone(),
                n: Some(3),
                cached: None,
            }),
            ..Planned::default()
        }];
        let spec = JobSpec {
            proof: Some(job.clone()),
            items: task.items.clone(),
            ..JobSpec::default()
        };
        let results = vec![fp.clone(), shot.clone(), judged.clone()];
        after_proof(&ops, &rec, &spec, &results);
        assert_eq!(read_base_cache(&ops).entries, std::slice::from_ref(&entry));
        let mut used = job.clone();
        used.runs[0].base = Some(BasePlan {
            definition: entry.definition.clone(),
            n: None,
            cached: Some(entry.reading.clone()),
        });
        let mut failed = rec.clone();
        failed.state = StepState::Failed;
        let spec = JobSpec {
            proof: Some(used.clone()),
            ..JobSpec::default()
        };
        after_proof(&ops, &failed, &spec, &results);
        assert_eq!(
            read_base_cache(&ops).entries.len(),
            1,
            "taken under this step's fingerprint"
        );
        used.runs[0].base.as_mut().unwrap().cached.as_mut().unwrap().fingerprint = "f".repeat(64);
        let spec = JobSpec {
            proof: Some(used),
            ..JobSpec::default()
        };
        after_proof(&ops, &failed, &spec, &results);
        assert!(read_base_cache(&ops).entries.is_empty(), "forgotten");
    }

    #[test]
    fn proof_base_key_follows_definition_bound_and_seed() {
        let mut job = ProofJob {
            integration: "a".repeat(40),
            ..ProofJob::default()
        };
        job.items.insert("a.shot".into(), item(Some(2.0)));
        job.items.insert("a.judge".into(), item(Some(2.0)));
        let none = BTreeMap::new();
        let chain = [("a.judge", &none), ("a.shot", &none)];
        let key = definition_hash(&job, &chain);
        assert_eq!(key, definition_hash(&job, &chain), "the same inputs give the same key");
        // The judge's source is part of what it reads, so its definition is part of the key.
        let mut other = job.clone();
        other.items.get_mut("a.shot").unwrap().args = "{out} --fast".into();
        assert_ne!(key, definition_hash(&other, &chain));
        let mut other = job.clone();
        other.bounds.insert("a.judge".into(), 3.0);
        assert_ne!(key, definition_hash(&other, &chain));
        let mut other = job.clone();
        other.proof.keep_caches = vec!["cache".into()];
        assert_ne!(key, definition_hash(&other, &chain));
        // The seed counts only for a run that takes it.
        let mut seeded = job.clone();
        seeded.seed = Some(7);
        assert_eq!(key, definition_hash(&seeded, &chain));
        seeded.items.get_mut("a.shot").unwrap().args = "{out} {seed}".into();
        let at7 = definition_hash(&seeded, &chain);
        seeded.seed = Some(8);
        assert_ne!(at7, definition_hash(&seeded, &chain));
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
            ..ProofRun::default()
        };
        check_run(3, "a.shot@scene=lobby", &run).unwrap();
        assert!(check_run(3, "../x", &run).is_err());
        assert!(check_run(3, FINGERPRINT_ITEM, &run).is_err());
        check_run(1, FINGERPRINT_ITEM, &ProofRun::default()).unwrap();
        assert!(check_run(1, "other", &ProofRun::default()).is_err());
        // A judge's source is an earlier run, never the fingerprint, itself or a later one.
        let judge = |from| ProofRun {
            item: "a.judge".into(),
            from: Some(from),
            ..ProofRun::default()
        };
        check_run(3, "a.judge", &judge(2)).unwrap();
        for from in [0, 1, 3, 4] {
            assert!(check_run(3, "a.judge", &judge(from)).is_err(), "from {from}");
        }
    }

    #[test]
    fn kill_case_reads_a_git_lfs_pointer_as_one() {
        let pointer = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
            "a".repeat(64)
        );
        assert!(lfs_pointer(pointer.as_bytes()));
        assert!(!lfs_pointer(b"version https://git-lfs.github.com/spec/v1\nno oid\n"));
        assert!(!lfs_pointer(b"a golden\n"));
        let long = format!("{pointer}{}", "x".repeat(LFS_POINTER_MAX));
        assert!(!lfs_pointer(long.as_bytes()), "a pointer is small");
    }

    #[test]
    fn kill_golden_dir_of_its_source_item() {
        assert!(of_source("alpha.shot", "alpha.shot"));
        assert!(of_source("alpha.shot@wide", "alpha.shot"));
        assert!(!of_source("alpha.shotgun", "alpha.shot"));
        assert!(!of_source("alpha.other", "alpha.shot"));
        assert!(!of_source("alpha.shot", ""));
    }
}
