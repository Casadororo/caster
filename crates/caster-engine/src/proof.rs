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
//!   result or unarmed item is a failure (an unarmed run of the slice's own preparation aside, below), and so is
//!   evidence over the cap (`EVIDENCE_TOO_LARGE`). The label is
//!   `passed` when every run passed and some run was selected because the diff touches an exam's class paths or an
//!   item's `affected_by`; `claimed` when every run passed and none was (only the planner's class, a brief line or a
//!   judge's source chose them: a display label); `failed` otherwise. A fingerprint not recorded is no receipt. One
//!   `proof.ran` line names the step, and the step's record keeps its digest (`StepProof::receipt`).
//! - **Report mode** (§6.5). Every run of an item the plan entry rebaselines (`Reason::Rebaseline`, which selects it
//!   whatever the diff touches) runs in report mode: its receipt line is marked `report` and counts toward no label
//!   (nor `covered`), it gets no fail-to-pass run, and its evidence's manifest is marked `candidate`, a candidate
//!   golden for the owner's accept. The merge counts such an item as missing until that accept exists.
//! - **The table against the candidates** (§6.5, SP19.d). A job with a rebaseline run that runs also gets the kill
//!   table of that item's specialist, and the item's candidate golden stands for its golden directory
//!   `golden/<item>/` ([`KillCase::rebaselined`], [`candidate_files`]: the run's evidence read back through its
//!   manifest, every file hashed again): every judge reading the item must pass the golden the owner's accept would
//!   write, and every mutant a spec makes from it must fail (it kills nothing, as the integration head does not hold
//!   it yet). The merge wants the table this step records to pass before it asks for the accept.
//! - **A specialist's own preparation** (§6.2). In a step `S<n>` of a specialist's charter track that an owner act
//!   opened, a run of an item of that specialist's exam that the integration head leaves unarmed, and that no brief
//!   line or rebaseline names (`caster_core::proof::SelectedRun::preparation`), is recorded `not_armed` as any
//!   unarmed run, its receipt line marked `preparation` with a note saying so: it counts toward no label (nor
//!   `covered`), no finding and no block. A receipt with nothing else to judge is `claimed`, proving nothing; the
//!   merge selects again and decides the same runs itself.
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
//! - **Kill table** (§7.6, lock 5 of §7.7; SP17.a, SP17.b). A slice that changes exam data gets the kill table of its
//!   candidate exams in the same job ([`plan_kill`], [`kill_table`]). An item is killed only by a known-bad the
//!   integration head holds as the owner's or the engine's commit brought it ([`owners_case`]), or by a mutant of a
//!   golden the integration head holds that its judge fails by a near miss ([`near_miss`]); every other item of the
//!   candidate exams is `unkilled` in `ratchet.ran`, and the receipt lists the unkilled items of its runs
//!   ([`unkilled_runs`]): the newest table that judged the item at the definition, bound and instruments it ran with
//!   decides, the step's own or an earlier one ([`prior_kills`]). Their passes never count toward a proven label.
//! - **Instruments after the Allow** (SP17.b). A slice that changes instrument paths is due only once the owner's
//!   Allow binds its lane head (`caster_state::proof::instruments_allowed`), checked again here when the step starts;
//!   then its runs and its kill table, which covers every specialist with an exam, use the subject's instruments
//!   ([`ProofJob::allowed`], `caster_flow::proof::Harness::allowed`), each the integration head's or the allowed
//!   commit's bytes. An exam-data change alone runs the integration head's instruments.
//! - **The night job** (§8, [`start_night`]). A proof step with no slice runs the quiet items
//!   (`caster_state::proof::Night`) on the integration head itself, planned as a slice's runs are, under the reserved
//!   name `nightly` (its receipt's `id`, its evidence directory); every run counts as measured, so its receipt is
//!   `passed` or `failed`. The engine's plan drains the agent steps for it and keeps the machine quiet while it runs.
//! - **Debt over existing work** (§6.2). A run selected only because the diff touches its `affected_by` (or as a
//!   judge's source) is a regression run ([`Planned::regression`]); its specialist's `debt.toml` at the integration
//!   head is read at the start into `job.json` ([`ProofJob::debt`]). One that fails by a value off its threshold, its
//!   evidence kept, with an entry of the same item and arguments, passes as debt when the failure is within the
//!   entry ([`ReceiptItem::debt`] names the file): every path its `result.json` lists as `failing` is one the entry
//!   lists, or, for an entry with no paths, its value is no worse than the entry's. Anything else is new debt and
//!   stays failed; a class-required, planned or brief run is never judged by debt. The job that measures a first
//!   exam's debt ([`start_debt`], [`measured_debt`]) runs the exam's regression runs on the integration head itself,
//!   with no subject commit; `crate::commit` commits what it measured.
//! - **The environment** (§6.5, SP19.e). The job reads, at its start, the fingerprint each specialist of its baseline
//!   runs records for its goldens at the integration head (`env.toml`, [`ProofJob::env`]). A baseline run judged
//!   `pass` or `fail` whose specialist records another fingerprint than the step's ends `env_changed`
//!   (`caster_core::proof::env_changed_item`): not passed and not blocking; a receipt whose counted runs all passed but
//!   those is `claimed`. A timeout, crash, missing result or unarmed run stays the failure it is. The re-measure
//!   ([`start_remeasure`], slice part `caster_core::proof::REMEASURE`) runs on the integration head itself: each golden
//!   directory's item again and each cited noise floor's item twice (`caster_core::proof::remeasure_runs`); its
//!   receipt is a `proof.ran` like any, which a noise-floor citation `remeasure@<sha8>` names, and what it captured
//!   ([`remeasured`]) waits for the owner's `caster baseline accept --env <sha8>` (`crate::commit`). The worker clears
//!   the proof trees' kept caches when the step's fingerprint is not the one they were last cleared under, and weekly
//!   (`caster_flow::proof::ProofTrees::clear_caches`, §7.9).

use crate::jobs::{self, ItemResult as JobResult, JobItem, JobSpec, JobTask};
use caster_contracts::config::ProofSection;
use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
use caster_contracts::proof::{
    Debt, DebtEntry, EvidenceFile, EvidenceManifest, Exam, ExamItem, ExamItemKind, Fingerprint, ItemResult, KillExpect,
    KillRow, KillTable, MutantDraw, MutantRange, ProofVariation, Receipt, ReceiptItem, ReceiptLabel,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_flow::proof::{Harness, ItemCall, ItemEnd, OperatorCall, OperatorEnd, ProofTree, ProofTrees};
use caster_op::{Ctx, EnvFacts, ProjectHandle};
use caster_state::proof::{Due, ProofView, Reason, SelectedRun};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one item's instrument runs before its process tree is killed and the item ends `timeout`. No exam field
/// gives one (specialists §7.3), so every item gets the same.
pub const ITEM_TIMEOUT: Duration = Duration::from_secs(caster_io::proofjob::ITEM_TIMEOUT_SECS);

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
    /// It runs in report mode (module docs): its item is one the plan entry rebaselines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report: bool,
    /// A run of the slice's own preparation (module docs, `caster_core::proof::SelectedRun::preparation`): ended
    /// `not_armed`, it counts toward nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preparation: bool,
    /// A regression run (selected only by the diff touching its `affected_by`, or as a judge's source): one that
    /// fails within its specialist's debt passes as debt (§6.2). A class-required, planned or brief run never does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub regression: bool,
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
    /// Some run not in report mode was selected because the diff touches an exam's class paths or an item's
    /// `affected_by`.
    pub covered: bool,
    /// The kill table the step runs, when the slice changes exam data or allowed instruments (module docs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill: Option<KillPlan>,
    /// The lane head whose instrument changes the owner's Allow binds, checked at the step's start (SP17.b): the runs
    /// and the kill table use the subject's instruments (`caster_flow::proof::Harness::allowed`). None for every other
    /// step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed: Option<String>,
    /// The digest of every file under `[proof] instrument_paths` the runs use ([`instruments_digest`]): part of what a
    /// kill is judged for.
    #[serde(default)]
    pub instruments: String,
    /// The items of the runs an earlier kill table that counts killed at the definition, threshold bound and
    /// instruments they run with ([`prior_kills`]), sorted.
    #[serde(default)]
    pub killed: Vec<String>,
    /// The specialist whose debt over existing work the job measures (module docs, §6.2): its regression items on
    /// the integration head itself, no slice; empty for a slice's proof job.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub measures: String,
    /// The debt the integration head records for the specialists of the job's regression runs (their `debt.toml`,
    /// read there at the start): a regression run that fails within it passes as debt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debt: Vec<DebtEntry>,
    /// The digest of the fingerprint each specialist of the job's baseline runs records for its goldens at the
    /// integration head (`env.toml`, §6.5), by specialist, read at the start: a baseline run of one whose record
    /// differs from the step's fingerprint ends `env_changed`. Empty for the re-measure, and when none records one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The environment's re-measure the job runs (module docs, §6.5); none for every other job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remeasure: Option<RemeasurePlan>,
}

/// What the environment's re-measure captures again (§6.5), decided at its start from the integration head.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemeasurePlan {
    /// The specialists re-measured, sorted: each records another fingerprint than the newest receipt's.
    pub specialists: Vec<String>,
    /// Each golden directory captured again.
    #[serde(default)]
    pub goldens: Vec<RemeasureGolden>,
    /// Each noise floor measured again.
    #[serde(default)]
    pub floors: Vec<RemeasureFloorPlan>,
    /// Each golden directory not captured again, `specialists/<id>/proof/golden/<name>`, and why.
    #[serde(default)]
    pub skipped: Vec<(String, String)>,
}

/// A golden directory the re-measure captures again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemeasureGolden {
    pub specialist: String,
    /// The directory, `golden/<name>` under the specialist's `proof/`.
    pub dir: String,
    /// The run (by index into the job's `runs`) whose artifacts replace it.
    pub run: usize,
    /// Its files at the integration head, `/`-separated under the directory, sorted: the capture must give each,
    /// and only those are written.
    pub files: Vec<String>,
}

/// A noise floor the re-measure measures again: its item's two runs, by index into the job's `runs`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemeasureFloorPlan {
    pub item: String,
    pub metric: String,
    /// The citation the exam holds.
    pub cited: String,
    pub runs: [usize; 2],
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
    /// Every item of the candidate exams, sorted: those the table kills none of are `unkilled`.
    #[serde(default)]
    pub candidates: Vec<String>,
    /// The digest of the instrument files the rows run ([`instruments_digest`]), the job's.
    #[serde(default)]
    pub instruments: String,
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
    /// A failing verdict of a known-bad or mutant row may kill its item (§7.6): a known-bad the integration head holds
    /// as the owner's or the engine's commit brought it, a mutant of a golden the integration head holds (and then only
    /// by a near miss). False kills nothing, with why in `weak`.
    #[serde(default)]
    pub kills: bool,
    #[serde(default)]
    pub weak: String,
    /// The job item whose candidate golden (the evidence of a rebaselined item's run in report mode, §6.5, SP19.d)
    /// stands for the case's golden directory `golden/<item>/` instead of the subject's files: the table judges the
    /// golden the owner's accept would write ([`candidate_files`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebaselined: Option<u32>,
    /// That run, by its place in [`ProofJob::runs`], while the job is planned.
    #[serde(skip)]
    pub rebaselined_run: Option<usize>,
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
    /// The repository paths its `result.json` listed as `failing` (§6.2), each as debt keeps it
    /// (`caster_formats::exam::failing_path`), sorted; empty when it listed none, or a list that does not read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<String>,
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
    // Instruments after the Allow (SP17.b): a slice that changes instrument paths runs its own only while the owner's
    // Allow binds its lane head, read again from the ledger now, not only when `next` ranked the step.
    if !due.instruments.is_empty() {
        let mut f = caster_io::ledger::Filter::default();
        f.kinds = vec!["owner.act".into(), "merge.refused".into()];
        let events = caster_io::ledger::Ledger::open(ops)?.read(&f)?;
        if !caster_state::proof::instruments_allowed(&events, &view.proof, slice, &due.instruments, &due.lane_head) {
            return Err(CasterError::new(
                ErrorCode::PolicyDenied,
                format!(
                    "the owner's Allow no longer binds {slice}'s instruments at {}: nothing runs until a new one does",
                    sha7(&due.lane_head)
                ),
            ));
        }
    }
    let worktrees = crate::mech::worktrees_dir(p);
    let trees = ProofTrees::new(ctx, &p.main_root, &worktrees);
    let outcome = trees.subject(&view.integration, &due.lane_head)?;
    if let caster_flow::proof::SubjectOutcome::Conflicts(paths) = &outcome {
        conflicts.clone_from(paths);
    }
    let subject = outcome.ready()?;
    plan_job(ctx, p, view, ops, step, slice, due, &subject.sha, false, "")
}

/// The night job of `view` (specialists §8, [`caster_state::proof::Night`]), for step `step`: the quiet runs of the
/// usable exams at the integration head, run on the integration head itself (no merge commit: lane head, integration
/// head and subject are the same commit), planned as a slice's runs are, under the reserved name
/// [`caster_state::proof::NIGHTLY`] (its receipt's `id` and its evidence directory). Every run counts as measured, so
/// its receipt is `passed` or `failed`, never `claimed`; it never gates a slice. `NOT_FOUND` when no night job is due.
pub(crate) fn start_night(
    ctx: &Ctx,
    p: &ProjectHandle,
    view: &ProofView,
    ops: &Path,
    step: &str,
) -> Result<Started, CasterError> {
    let night = &view.night;
    if !night.due || night.selection.is_empty() || !full_sha(&view.integration) {
        return Err(CasterError::new(ErrorCode::NotFound, "no night job is due"));
    }
    let mut due = Due::default();
    due.lane_head = view.integration.clone();
    due.selection = night.selection.clone();
    plan_job(
        ctx,
        p,
        view,
        ops,
        step,
        caster_state::proof::NIGHTLY,
        &due,
        &view.integration,
        true,
        "",
    )
}

/// The slice part of a debt job's step and evidence (`debt@<specialist>`), and its helpers: no slice ID holds `@`, so
/// it names no slice's lane or evidence. Defined in `caster-state`, whose machine card names a queued debt job too.
pub use caster_state::proof::{DEBT_PREFIX, debt_of, debt_slice};

/// The step that measures `specialist`'s debt over existing work (§6.2, module docs): its exam's regression runs
/// (`caster_state::proof::regression_runs`), planned as a slice's proof runs are, on the integration head itself (no
/// subject commit), its evidence under `evidence/debt@<specialist>/<integration>/`. `NOT_FOUND` when the integration
/// head holds no usable exam of the specialist, or one with no regression run.
pub(crate) fn start_debt(
    ctx: &Ctx,
    p: &ProjectHandle,
    view: &ProofView,
    ops: &Path,
    step: &str,
    specialist: &str,
) -> Result<Started, CasterError> {
    let at = sha7(&view.integration);
    let exam = view
        .exams
        .get(specialist)
        .filter(|_| !view.invalid.contains_key(specialist) && full_sha(&view.integration))
        .ok_or_else(|| CasterError::new(ErrorCode::NotFound, format!("no usable exam of {specialist} at {at}")))?;
    let selection = caster_state::proof::regression_runs(exam, specialist);
    if selection.runs.is_empty() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("the exam of {specialist} at {at} has no regression run"),
        ));
    }
    let mut due = Due::default();
    due.lane_head = view.integration.clone();
    due.selection = selection;
    let mut started = plan_job(
        ctx,
        p,
        view,
        ops,
        step,
        &debt_slice(specialist),
        &due,
        &view.integration,
        false,
        specialist,
    )?;
    // In a debt job, `regression` marks the runs the debt records: the items `[regression] items` lists, not the
    // sources their judges read.
    if let Some(job) = started.task.proof.as_mut() {
        for pl in &mut job.runs {
            pl.regression = exam.regression.items.contains(&pl.item);
        }
    }
    Ok(started)
}

/// The step of the environment's re-measure (§6.5, module docs) of `specialists` (each with a usable exam at the
/// integration head of `view`): every golden directory its exam's items name captured again and every cited noise
/// floor's item run twice (`caster_core::proof::remeasure_runs`), planned as a slice's proof runs are, on the
/// integration head itself, its evidence under `evidence/remeasure/<integration>/`. A golden directory that holds
/// anything but regular files is not captured again. `NOT_FOUND` when no specialist is left to re-measure.
pub(crate) fn start_remeasure(
    ctx: &Ctx,
    p: &ProjectHandle,
    view: &ProofView,
    ops: &Path,
    step: &str,
    specialists: &[String],
) -> Result<Started, CasterError> {
    let at = sha7(&view.integration);
    if !full_sha(&view.integration) {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            "no integration head to re-measure",
        ));
    }
    let git = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env))?;
    let tree = git.tree_files(&view.integration)?;
    let mut plan = RemeasurePlan::default();
    let mut selection = caster_state::proof::Selection::default();
    for sp in specialists {
        let Some(exam) = view.exams.get(sp).filter(|_| !view.invalid.contains_key(sp)) else {
            continue;
        };
        // The golden directories at the integration head, each with its files; one holding a link, a gitlink or
        // anything but a regular file is not captured again.
        let prefix = format!("specialists/{sp}/proof/golden/");
        let mut dirs: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
        for f in tree.iter().filter(|f| f.path.starts_with(&prefix)) {
            let Some((name, rel)) = f.path[prefix.len()..].split_once('/') else {
                continue;
            };
            let entry = dirs.entry(name.to_string()).or_default();
            entry.0.push(rel.to_string());
            if !matches!(f.mode.as_str(), "100644" | "100755") {
                entry.1 = true;
            }
        }
        let mut names = Vec::new();
        for (name, (_, odd)) in &dirs {
            if *odd {
                plan.skipped.push((
                    format!("{prefix}{name}"),
                    "it holds a link, a submodule or another entry that is no regular file".into(),
                ));
            } else {
                names.push(name.clone());
            }
        }
        let r = caster_state::proof::remeasure_runs(exam, sp, &names);
        let offset = selection.runs.len();
        for (dir, i) in &r.goldens {
            let name = dir.strip_prefix("golden/").unwrap_or(dir);
            let mut files = dirs.get(name).map(|d| d.0.clone()).unwrap_or_default();
            files.sort();
            plan.goldens.push(RemeasureGolden {
                specialist: sp.clone(),
                dir: dir.clone(),
                run: offset + i,
                files,
            });
        }
        for f in &r.floors {
            plan.floors.push(RemeasureFloorPlan {
                item: f.item.clone(),
                metric: f.metric.clone(),
                cited: f.cited.clone(),
                runs: [offset + f.runs[0], offset + f.runs[1]],
            });
        }
        plan.skipped.extend(
            r.skipped
                .iter()
                .map(|(d, why)| (format!("specialists/{sp}/proof/{d}"), why.clone())),
        );
        selection.runs.extend(r.selection.runs);
        plan.specialists.push(sp.clone());
    }
    if plan.specialists.is_empty() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no specialist with a usable exam at {at} is left to re-measure"),
        ));
    }
    plan.specialists.sort();
    let mut due = Due::default();
    due.lane_head = view.integration.clone();
    due.selection = selection;
    let mut started = plan_job(
        ctx,
        p,
        view,
        ops,
        step,
        caster_state::proof::REMEASURE,
        &due,
        &view.integration,
        false,
        "",
    )?;
    if let Some(job) = started.task.proof.as_mut() {
        job.env.clear();
        job.remeasure = Some(plan);
    }
    Ok(started)
}

/// The runs, job items and `job.json` proof part of a proof step that measures `due` on `subject` (module docs): a
/// slice's (on its would-be merge commit), the night job's (`night`: every run counts as measured, and the job names
/// no slice), or a debt job's, whose specialist `measures` names (both on the integration head itself).
#[allow(clippy::too_many_arguments)]
fn plan_job(
    ctx: &Ctx,
    p: &ProjectHandle,
    view: &ProofView,
    ops: &Path,
    step: &str,
    slice: &str,
    due: &Due,
    subject: &str,
    night: bool,
    measures: &str,
) -> Result<Started, CasterError> {
    let worktrees = crate::mech::worktrees_dir(p);
    // Report mode (module docs): every run of an item the plan entry rebaselines.
    let report = due.selection.report();
    let mut job = ProofJob {
        slice: slice.to_string(),
        main_root: slash(&p.main_root),
        worktrees: slash(&worktrees),
        ops: slash(ops),
        integration: view.integration.clone(),
        lane_head: due.lane_head.clone(),
        subject: subject.to_string(),
        proof: view.proof.clone(),
        covered: night
            || due
                .selection
                .runs
                .iter()
                .any(|r| !report.contains(&r.item) && r.covers()),
        allowed: (!due.instruments.is_empty()).then(|| due.lane_head.clone()),
        measures: measures.to_string(),
        ..ProofJob::default()
    };
    let at = sha7(&view.integration);
    let git = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env))?;
    // The instruments the runs use: the integration head's, or the subject's for an allowed change.
    let overlay = if job.allowed.is_some() {
        job.subject.clone()
    } else {
        view.integration.clone()
    };
    job.instruments = instruments_digest(&view.proof, &git.tree_files(&overlay)?);
    // Each run of the selection: a definition to run, or a result recorded now.
    let mut defs: Vec<Option<&ExamItem>> = Vec::new();
    for (i, run) in due.selection.runs.iter().enumerate() {
        let def = view.exams.get(&run.specialist).and_then(|e| e.items.get(&run.item));
        let mut pl = Planned {
            item: run.item.clone(),
            args: run.args.clone(),
            report: report.contains(&run.item),
            preparation: run.preparation,
            // Only the diff touching its `affected_by`, or judges that are all regression runs reading it, selected
            // it: debt may cover it.
            regression: caster_state::proof::is_regression(&due.selection, i),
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
    // The debt the integration head records for the specialists of the regression runs that run (§6.2): read there,
    // never in the lane's tree. One that does not read covers nothing.
    if measures.is_empty() {
        let specialists: std::collections::BTreeSet<&str> = due
            .selection
            .runs
            .iter()
            .zip(&job.runs)
            .filter(|(_, pl)| pl.regression && pl.n.is_some())
            .map(|(r, _)| r.specialist.as_str())
            .collect();
        for sp in specialists {
            let text = git.show_file(&view.integration, &caster_formats::exam::debt_path(sp));
            if let Ok(Some(d)) = text.map(|t| t.and_then(|t| caster_formats::exam::parse_debt(&t).ok())) {
                let own = |e: &DebtEntry| e.item.split_once('.').is_some_and(|(owner, _)| owner == sp);
                job.debt.extend(d.debt.into_iter().filter(own));
            }
        }
    }
    // The definitions the runs read, and the seed (a fail-to-pass run's key holds it).
    for (i, d) in defs.iter().enumerate() {
        if let Some(d) = d.filter(|_| job.runs[i].n.is_some()) {
            job.items.insert(job.runs[i].item.clone(), d.clone());
        }
    }
    // The rebaseline runs that run (§6.5, SP19.d): their candidate goldens get the kill table in the same job.
    let rebaselined: BTreeMap<String, usize> = due
        .selection
        .runs
        .iter()
        .enumerate()
        .filter(|(i, r)| r.reasons.contains(&Reason::Rebaseline) && job.runs[*i].n.is_some())
        .map(|(i, r)| (r.item.clone(), i))
        .collect();
    // The environment the goldens of the baseline runs' specialists were captured in (§6.5), read at the integration
    // head: a record that is not a file or does not parse is none, so the runs are judged as every run is.
    if slice != caster_state::proof::REMEASURE {
        let specialists: std::collections::BTreeSet<&str> = job
            .items
            .iter()
            .filter(|(_, d)| d.tier == Some(caster_contracts::proof::ExamTier::Baseline))
            .filter_map(|(name, _)| name.split_once('.').map(|(sp, _)| sp))
            .collect();
        for sp in specialists {
            let text = git.show_file(&view.integration, &caster_formats::exam::env_path(sp));
            if let Ok(Some(env)) = text.map(|t| t.and_then(|t| caster_formats::exam::parse_env(&t).ok())) {
                job.env.insert(
                    sp.to_string(),
                    caster_io::receipts::fingerprint_digest(&env.fingerprint),
                );
            }
        }
    }
    // The kill table (§7.6): planned now, from the subject's exam data, its rows numbered after the selection's runs.
    let mut kill = if due.kill || !rebaselined.is_empty() {
        let mut f = caster_io::ledger::Filter::default();
        f.kinds = vec!["merged".into()];
        let merged = caster_io::ledger::Ledger::open(ops)?
            .read(&f)?
            .into_iter()
            .filter_map(|l| match l.event {
                caster_contracts::ledger::Event::Merged(m) => Some(m.sha.trim().to_ascii_lowercase()),
                _ => None,
            })
            .filter(|sha| !sha.is_empty())
            .collect();
        let kill_at = KillAt {
            subject: &job.subject,
            lane_head: &due.lane_head,
            overlay: &overlay,
            allowed: job.allowed.is_some(),
            merged,
            rebaselined,
        };
        let mut plan = plan_kill(&git, view, &kill_at)?;
        plan.instruments = job.instruments.clone();
        Some(plan)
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
        // A run in report mode counts toward nothing, so its reading on the integration head would show nothing.
        if job.runs[i].n.is_none() || job.runs[i].report || !fail_to_pass(&due.selection.runs[i], &view.exams) {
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
        // Two runs of one item with the same arguments (a re-measure's noise floor, §6.5) keep their evidence apart.
        let mut name = run_name(&pl.item, &pl.args, n);
        if items.iter().any(|it| it.name == name) {
            name = format!("run-{n}");
        }
        items.push(JobItem {
            name,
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
            // A candidate golden is the evidence of the job item its run is numbered now.
            if let Some(i) = row.rebaselined_run {
                row.rebaselined = job.runs.get(i).and_then(|pl| pl.n);
                if row.rebaselined.is_none() && row.note.is_empty() {
                    row.note = "the run of its candidate golden does not run in this step".into();
                }
            }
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
    job.killed = prior_kills(ops, &job);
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
    proof.subject = subject.to_string();
    Ok(Started {
        task: JobTask {
            step: step.to_string(),
            kind: StepKind::Proof,
            slice: (!night).then(|| slice.to_string()),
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
        let fingerprint = trees.fingerprint(&spec.step, &job.proof)?;
        // Lane-built code writes the kept caches (§7.9): a new fingerprint, or a week, clears them before any run.
        trees.clear_caches(&job.proof, &fingerprint_digest(&fingerprint), Utc::now())?;
        return Ok(ProofResult {
            fingerprint: Some(fingerprint),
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
        allowed: job.allowed.as_deref(),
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
    if res.end == RunEnd::Value
        && let Some(inv) = &ran.invocation
    {
        res.failing = failing_of(&inv.out);
    }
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
        // A run of the slice's commit in report mode keeps a candidate golden; a base run never does.
        m.candidate = !run.base && job.runs.iter().any(|p| p.n == Some(n) && p.report);
        keep_evidence(job, subject, &item.name, &inv.out, m, &mut res)?;
    }
    Ok(res)
}

/// The paths a run's `result.json` lists as `failing` (§6.2), read before its evidence is moved: each kept as
/// `caster_formats::exam::failing_path` keeps it, sorted and once. A list that is not an array of such paths, or
/// longer than `caster_formats::exam::FAILING_MAX`, reads as none: the run then counts as failing as a whole.
fn failing_of(out: &Path) -> Vec<String> {
    let Some(bytes) = read_capped(&out.join(caster_flow::proof::RESULT_FILE), RESULT_MAX_BYTES) else {
        return Vec::new();
    };
    let Some(list) = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.get("failing").and_then(|f| f.as_array().cloned()))
    else {
        return Vec::new();
    };
    if list.len() > caster_formats::exam::FAILING_MAX {
        return Vec::new();
    }
    let mut paths = Vec::new();
    for v in &list {
        match v.as_str().and_then(caster_formats::exam::failing_path) {
            Some(p) => paths.push(p),
            None => return Vec::new(),
        }
    }
    paths.sort();
    paths.dedup();
    paths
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
    // A fingerprint with a failed command is no new environment: under it every run is judged (§6.5).
    let digest = fingerprint_digest(&fingerprint);
    let env_digest = if caster_io::receipts::fingerprint_failed(&fingerprint) {
        String::new()
    } else {
        digest.clone()
    };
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
                if env_changed(job, pl, &it, &env_digest) {
                    let sp = pl.item.split_once('.').map_or("", |(sp, _)| sp);
                    let recorded = job.env.get(sp).map_or("", String::as_str);
                    it.result = ItemResult::EnvChanged;
                    it.note = format!(
                        "not judged: {sp}'s goldens carry another environment (fingerprint {}, this step's {}); \
                         the owner's accept of the re-measure closes this (caster baseline accept --env){}",
                        recorded.get(..8).unwrap_or(recorded),
                        digest.get(..8).unwrap_or(&digest),
                        if it.note.is_empty() {
                            String::new()
                        } else {
                            format!("; it read {}", it.note)
                        }
                    );
                } else if pl.regression && it.result == ItemResult::Fail {
                    as_debt(job, pl, r, &mut it);
                }
            }
        }
        // Only a run that passed on the subject is judged by its base reading.
        if let Some(b) = pl.base.as_ref().filter(|_| it.result == ItemResult::Pass) {
            let reading = base_of(job, &rec.step, pl, b, &by_n, &digest)?;
            fail_on_base(job, &reading, &mut it);
        }
        it.report = pl.report;
        // Only an unarmed end is the preparation's to forgive: a run that ran is judged as any other.
        if pl.preparation && it.result == ItemResult::NotArmed {
            it.preparation = true;
            it.note = format!("{} (its specialist's own preparation: counts toward nothing)", it.note);
        }
        items.push(it);
    }
    // A run in report mode counts toward no label: its result is the owner's to judge, against the old golden. Nor
    // does an unarmed run of the slice's own preparation: nothing ran. Runs not judged for their goldens' environment
    // (§6.5) neither pass nor fail: with only them missing, it is claimed.
    let counted: Vec<&ReceiptItem> = items.iter().filter(|i| !i.report && !i.preparation).collect();
    let passed = counted.iter().all(|i| i.result == ItemResult::Pass);
    let env_only = counted
        .iter()
        .all(|i| matches!(i.result, ItemResult::Pass | ItemResult::EnvChanged));
    let label = match (passed, job.covered) {
        (true, true) => ReceiptLabel::Passed,
        (true, false) => ReceiptLabel::Claimed,
        _ if env_only => ReceiptLabel::Claimed,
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
    let good = counted.iter().filter(|i| i.result == ItemResult::Pass).count();
    let unjudged = counted.iter().filter(|i| i.result == ItemResult::EnvChanged).count();
    let reported = items.iter().filter(|i| i.report).count();
    let preparing = items.iter().filter(|i| !i.report && i.preparation).count();
    let mut lines = vec![format!(
        "{}: {good} of {} proof runs passed on {} (lane {}, integration {}){}{}{}",
        label.as_str(),
        counted.len(),
        sha7(&job.subject),
        sha7(&job.lane_head),
        sha7(&job.integration),
        match unjudged {
            0 => String::new(),
            1 => "; 1 run not judged (env_changed)".to_string(),
            n => format!("; {n} runs not judged (env_changed)"),
        },
        match reported {
            0 => String::new(),
            1 => "; 1 run in report mode".to_string(),
            n => format!("; {n} runs in report mode"),
        },
        match preparing {
            0 => String::new(),
            1 => "; 1 run not armed yet in its specialist's own preparation".to_string(),
            n => format!("; {n} runs not armed yet in their specialist's own preparation"),
        }
    )];
    for i in items.iter().filter(|i| i.report || i.result != ItemResult::Pass) {
        let args: String = i.args.iter().map(|(k, v)| format!(" {k}={v}")).collect();
        let note = if i.note.is_empty() {
            String::new()
        } else {
            format!(": {}", i.note)
        };
        let report = if i.report {
            " (report mode: a candidate golden for the owner's accept)"
        } else {
            ""
        };
        lines.push(format!("{}{args}: {}{note}{report}", i.item, i.result.as_str()));
    }
    out.items = items;
    Ok((out, lines))
}

/// Whether run `pl`, judged `it`, ends `env_changed` (§6.5): a value the engine judged (`pass` or `fail`) of a
/// baseline item whose specialist records another fingerprint for its goldens than the step's (`digest`, empty when
/// the step's fingerprint was not measured whole: never then), never in report mode.
fn env_changed(job: &ProofJob, pl: &Planned, it: &ReceiptItem, digest: &str) -> bool {
    !pl.report
        && !digest.is_empty()
        && matches!(it.result, ItemResult::Pass | ItemResult::Fail)
        && job
            .items
            .get(&pl.item)
            .is_some_and(|d| caster_state::proof::env_changed_item(&pl.item, d, &job.env, digest))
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

// ───────────────────────────── debt over existing work (§6.2)

/// A failing regression run of a slice's job judged against the debt its specialist's `debt.toml` records at the
/// integration head (`job.debt`): within it, the run passes as debt, its `debt` naming the file and its note saying
/// why; beyond it, the note names the new debt. Only a value off the threshold with its evidence kept can be debt
/// (a timeout, a crash, a missing value or evidence over the cap never is); a run with no entry of the same item and
/// arguments stays failed.
fn as_debt(job: &ProofJob, pl: &Planned, r: &JobResult, it: &mut ReceiptItem) {
    let Some(p) = r
        .proof
        .as_ref()
        .filter(|p| r.error.is_none() && p.end == RunEnd::Value && !p.over_cap)
    else {
        return;
    };
    let (Some(v), Some(def)) = (p.value, job.items.get(&pl.item)) else {
        return;
    };
    let Some(entry) = job.debt.iter().find(|d| d.item == pl.item && d.args == pl.args) else {
        return;
    };
    let specialist = pl.item.split_once('.').map_or("", |(s, _)| s);
    let file = format!(
        "{}@{}",
        caster_formats::exam::debt_path(specialist),
        job.integration.get(..8).unwrap_or_default()
    );
    match within(def, job.bounds.get(&pl.item).copied(), v, &p.failing, entry) {
        Ok(how) => {
            it.result = ItemResult::Pass;
            it.note = format!("{}; within the debt {file} records ({how})", it.note);
            it.debt = file;
        }
        Err(why) => it.note = format!("{}; new debt beyond {file}: {why}", it.note),
    }
}

/// Whether a failing run (`value`, the `failing` paths it listed) is within debt `entry` of its item `def`: with
/// paths in the entry, every path it lists is one of them (a run listing none is new debt); without, its value is no
/// worse than the entry's under the bound it was judged by (`caster_state::proof::no_worse`, `bound` the
/// `threshold_from` one). `Ok` says how, `Err` why not.
fn within(
    def: &ExamItem,
    bound: Option<f64>,
    value: f64,
    failing: &[String],
    entry: &DebtEntry,
) -> Result<String, String> {
    if !entry.failing.is_empty() {
        if failing.is_empty() {
            return Err("it lists no failing paths, and the debt is per path".into());
        }
        let new: Vec<&str> = failing
            .iter()
            .filter(|p| !entry.failing.contains(p))
            .map(String::as_str)
            .collect();
        if !new.is_empty() {
            let shown: Vec<&str> = new.iter().take(3).copied().collect();
            let more = new.len().saturating_sub(shown.len());
            return Err(format!(
                "failing {}{}",
                shown.join(", "),
                if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                }
            ));
        }
        return Ok(format!(
            "{} failing path{} it lists",
            failing.len(),
            if failing.len() == 1 { "" } else { "s" }
        ));
    }
    let Some(was) = entry.value else {
        return Err("the debt records no value for it".into());
    };
    if caster_state::proof::no_worse(def, value, was, bound) {
        Ok(format!("{value}, no worse than the {was} it records"))
    } else {
        Err(format!("{value}, worse than the {was} it records"))
    }
}

/// What a debt job measured (§6.2, module docs), from its `spec` and `results`: the debt of every run of an item
/// `[regression] items` lists that the engine judged off its threshold with its evidence kept (its value and the
/// paths its `result.json` listed), and the step's lines: how many failed and passed, and each run that gave nothing
/// to judge (not armed, a timeout, a crash, a missing value, evidence over the cap), which is no debt. `Err` when
/// the job is no debt job, its fingerprint was not recorded, or no regression run gave a value.
pub(crate) fn measured_debt(
    rec: &StepRecord,
    spec: &JobSpec,
    results: &[JobResult],
) -> Result<(Debt, Vec<String>), String> {
    let job = spec.proof.as_ref().ok_or("the step's job is no proof job")?;
    if job.measures.is_empty() {
        return Err("the step's job measures no debt".into());
    }
    let by_n: BTreeMap<u32, &JobResult> = results.iter().map(|r| (r.n, r)).collect();
    recorded_fingerprint(&by_n)?;
    let mut debt = Debt::default();
    debt.measured = job.integration.clone();
    debt.step = rec.step.clone();
    let (mut passed, mut unmeasured) = (0usize, Vec::new());
    for pl in job.runs.iter().filter(|pl| pl.regression) {
        let run = caster_state::proof::run_text(&pl.item, &pl.args);
        let mut it = ReceiptItem::default();
        let mut r_used = None;
        match pl.n {
            None => {
                it.result = pl.result;
                it.note = pl.note.clone();
            }
            Some(n) => {
                let r = by_n.get(&n).ok_or_else(|| format!("job item {n} has no result"))?;
                judge(job, pl, r, &mut it);
                r_used = Some(*r);
            }
        }
        let kept = r_used.and_then(|r| r.proof.as_ref()).filter(|p| !p.over_cap);
        match (it.result, kept, it.value) {
            (ItemResult::Pass, _, _) => passed += 1,
            (ItemResult::Fail, Some(p), Some(v)) => {
                let mut e = DebtEntry::default();
                e.item = pl.item.clone();
                e.args = pl.args.clone();
                e.value = Some(v);
                e.failing = p.failing.clone();
                debt.debt.push(e);
            }
            _ => unmeasured.push(format!("{run}: {}: {}", it.result.as_str(), it.note)),
        }
    }
    if passed + debt.debt.len() == 0 {
        return Err(format!(
            "no regression run of {} gave a value to judge: {}",
            job.measures,
            unmeasured.join("; ")
        ));
    }
    let mut lines = vec![format!(
        "debt of {} on {}: {} regression run{} fail, {passed} pass",
        job.measures,
        sha7(&job.integration),
        debt.debt.len(),
        if debt.debt.len() == 1 { "" } else { "s" }
    )];
    for e in &debt.debt {
        let paths = if e.failing.is_empty() {
            String::new()
        } else {
            format!(
                " ({} failing path{})",
                e.failing.len(),
                if e.failing.len() == 1 { "" } else { "s" }
            )
        };
        lines.push(format!(
            "in debt: {}: {}{paths}",
            caster_state::proof::run_text(&e.item, &e.args),
            e.value.map_or_else(String::new, |v| v.to_string())
        ));
    }
    lines.extend(unmeasured.into_iter().map(|u| format!("not measured: {u}")));
    Ok((debt, lines))
}

// ───────────────────────────── the environment's re-measure (§6.5)

/// One golden directory the re-measure captured again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    pub specialist: String,
    /// `golden/<name>` under the specialist's `proof/`.
    pub dir: String,
    /// Each file the integration head holds there: its repository path and the bytes the capture gave it.
    pub files: Vec<(String, Vec<u8>)>,
}

/// What a re-measure measured, read back from its job ([`remeasured`]): what the owner's accept commits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Remeasured {
    /// The integration head it ran on, a full SHA.
    pub head: String,
    /// Its proof step.
    pub step: String,
    /// The fingerprint its step recorded.
    pub fingerprint: Fingerprint,
    /// The specialists re-measured, sorted.
    pub specialists: Vec<String>,
    /// The golden directories captured again.
    pub goldens: Vec<Captured>,
    /// The golden directories not captured again, by repository path, and why: they stay as they are.
    pub kept: Vec<(String, String)>,
    /// Each noise floor and the values of its two runs, or why it gave none.
    pub floors: Vec<(RemeasureFloorPlan, FloorValues)>,
}

/// The values of a noise floor's two runs in a re-measure ([`Remeasured::floors`]), or why it gave none.
pub type FloorValues = Result<(f64, f64), String>;

/// The largest evidence manifest a re-measure's golden is read back by.
const REMEASURE_MANIFEST_MAX: u64 = 4 * 1024 * 1024;

/// What the re-measure of step `rec` captured (§6.5, module docs), from its job's `spec` and `results`: each golden
/// directory whose run passed its own threshold with its evidence kept, every file the integration head holds there
/// read back from that evidence (a regular file under the evidence directory, no link on the way, its bytes the
/// SHA-256 its manifest names, the manifest the step's run's); the rest kept as they are, with why. Each noise floor's
/// two values. `Err` when the job is no re-measure or its fingerprint was not recorded or not measured whole
/// (`caster_io::receipts::fingerprint_failed`).
pub(crate) fn remeasured(rec: &StepRecord, spec: &JobSpec, results: &[JobResult]) -> Result<Remeasured, String> {
    let job = spec.proof.as_ref().ok_or("the step's job is no proof job")?;
    let plan = job.remeasure.as_ref().ok_or("the step's job is no re-measure")?;
    let by_n: BTreeMap<u32, &JobResult> = results.iter().map(|r| (r.n, r)).collect();
    let fingerprint = recorded_fingerprint(&by_n)?;
    if caster_io::receipts::fingerprint_failed(&fingerprint) {
        return Err(
            "its fingerprint was not measured whole (no OS, or a command that failed): it records no environment"
                .into(),
        );
    }
    let mut out = Remeasured {
        head: job.integration.clone(),
        step: rec.step.clone(),
        fingerprint,
        specialists: plan.specialists.clone(),
        ..Remeasured::default()
    };
    out.kept.clone_from(&plan.skipped);
    let cap = u64::from(job.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    for g in &plan.goldens {
        let at = format!("specialists/{}/proof/{}", g.specialist, g.dir);
        match captured(job, rec, &by_n, g, cap) {
            Ok(files) => out.goldens.push(Captured {
                specialist: g.specialist.clone(),
                dir: g.dir.clone(),
                files: files
                    .into_iter()
                    .map(|(rel, bytes)| (format!("{at}/{rel}"), bytes))
                    .collect(),
            }),
            Err(why) => out.kept.push((at, why)),
        }
    }
    for f in &plan.floors {
        let value = |i: usize| -> Result<f64, String> {
            let pl = job.runs.get(i).ok_or("its run is not in the job")?;
            let n = pl.n.ok_or_else(|| format!("its run did not run: {}", pl.note))?;
            let p = by_n
                .get(&n)
                .and_then(|r| r.proof.as_ref())
                .ok_or("its run left no result")?;
            match (p.end, p.value) {
                (RunEnd::Value, Some(v)) if v.is_finite() => Ok(v),
                _ => Err(format!("its run gave no value: {}", p.why)),
            }
        };
        let read = value(f.runs[0]).and_then(|a| value(f.runs[1]).map(|b| (a, b)));
        out.floors.push((f.clone(), read));
    }
    Ok(out)
}

/// The files of golden directory `g` as its re-measure run captured them (module docs of [`remeasured`]), each
/// `/`-separated under the directory with its bytes; `Err` says why the directory is kept as it is.
fn captured(
    job: &ProofJob,
    rec: &StepRecord,
    by_n: &BTreeMap<u32, &JobResult>,
    g: &RemeasureGolden,
    cap: u64,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let pl = job.runs.get(g.run).ok_or("its run is not in the job")?;
    let n = pl.n.ok_or_else(|| format!("its run did not run: {}", pl.note))?;
    let r = by_n.get(&n).ok_or("its run left no result")?;
    let mut it = ReceiptItem::default();
    judge(job, pl, r, &mut it);
    if it.result != ItemResult::Pass {
        return Err(format!(
            "its run of {} ended {}: {}",
            pl.item,
            it.result.as_str(),
            it.note
        ));
    }
    let p = r.proof.as_ref().ok_or("its run left no result")?;
    if p.over_cap || p.evidence.is_empty() {
        return Err("its run kept no evidence".into());
    }
    let ops = Path::new(&job.ops);
    let dir = ops.join(&p.evidence);
    if caster_io::fsx::link_below(ops, &dir).is_some() || !caster_io::fsx::real_dir(&dir) {
        return Err("its evidence directory is not a real directory under the ops dir".into());
    }
    let m: EvidenceManifest = read_capped(&dir.join(MANIFEST_FILE), REMEASURE_MANIFEST_MAX)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or("its evidence manifest does not read")?;
    if m.step != rec.step || m.item != pl.item || m.args != pl.args {
        return Err("its evidence manifest is not its run's".into());
    }
    let mut out = Vec::new();
    for rel in &g.files {
        let entry = m
            .files
            .iter()
            .find(|f| &f.path == rel)
            .ok_or_else(|| format!("the capture gives no {rel}, which the golden holds"))?;
        let path = dir.join(rel);
        if caster_io::fsx::link_below(&dir, &path).is_some() {
            return Err(format!("{rel} is reached through a link"));
        }
        let bytes = read_capped(&path, cap).ok_or_else(|| format!("{rel} does not read"))?;
        if caster_io::fsx::sha256_hex(&bytes) != entry.sha256 {
            return Err(format!("{rel} is not the file its manifest names"));
        }
        out.push((rel.clone(), bytes));
    }
    Ok(out)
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

/// The SHA-256 of a fingerprint's JSON: two steps measured under the same fingerprint when their digests are equal
/// (`caster_io::receipts::fingerprint_digest`, which the merge reads `env.toml` by).
pub(crate) fn fingerprint_digest(f: &Fingerprint) -> String {
    caster_io::receipts::fingerprint_digest(f)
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
    /// The run (by its place in [`ProofJob::runs`]) whose candidate golden stands for it ([`KillCase::rebaselined`]).
    rebaselined: Option<usize>,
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

/// Where a kill table is planned (§7.6): the subject, the lane head, the commit the overlay's instruments and operators
/// come from (the integration head, or the subject for an allowed change), and the integration commits a `merged`
/// line names (lower case, each a prefix of the commit it names), so a known-bad a slice brought kills nothing.
struct KillAt<'a> {
    subject: &'a str,
    lane_head: &'a str,
    overlay: &'a str,
    allowed: bool,
    merged: Vec<String>,
    /// Each item the plan entry rebaselines whose run in report mode runs in this job, with that run's place in
    /// [`ProofJob::runs`]: its candidate golden stands for `golden/<item>/` (SP19.d).
    rebaselined: BTreeMap<String, usize>,
}

/// The kill table of the slice whose lane head is `at.lane_head` (§7.6, module docs): for each specialist directory
/// its diff changes exam data under ([`caster_state::proof::kill_table_dir`]), and for an allowed change of
/// instruments every specialist with an exam at the subject, the candidate exam at the subject and its rows, from the
/// subject's goldens, known-bads and mutant specs; each mutant's operator found where the overlay takes it from and
/// its parameters drawn from OS randomness now. A row that cannot run is recorded with why; one that may kill says so
/// ([`KillCase::kills`]).
fn plan_kill(git: &caster_io::gitx::Git, view: &ProofView, at: &KillAt<'_>) -> Result<KillPlan, CasterError> {
    let mut dirs: Vec<String> = Vec::new();
    for p in git.slice_paths(&view.integration, at.lane_head)? {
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
    // A rebaselined item's candidate golden is judged as the golden it would become (SP19.d): its specialist's table.
    for item in at.rebaselined.keys() {
        if let Some((d, _)) = item.split_once('.') {
            let id = view
                .exams
                .keys()
                .find(|k| k.as_str() == d)
                .cloned()
                .unwrap_or_else(|| d.to_string());
            if !dirs.contains(&id) {
                dirs.push(id);
            }
        }
    }
    let tree = git.tree_files(at.subject)?;
    // Allowed instruments can change what any judge measures: every specialist's exam gets its table.
    if at.allowed {
        for f in &tree {
            let Some(id) = f
                .path
                .strip_prefix("specialists/")
                .and_then(|r| r.split_once('/'))
                .map(|(id, _)| id)
            else {
                continue;
            };
            if f.path == caster_formats::exam::exam_path(id) && !dirs.iter().any(|d| d == id) {
                dirs.push(id.to_string());
            }
        }
    }
    dirs.sort();
    let head: BTreeMap<String, (String, String)> = git
        .tree_files(&view.integration)?
        .into_iter()
        .map(|f| (f.path, (f.mode, f.oid)))
        .collect();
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
        plan_specialist(git, view, at, id, &tree, &head, &mut plan)?;
    }
    plan.candidates.sort();
    plan.candidates.dedup();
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
/// table again, and the static ratchet refuses one that disarms it. A known-bad row may kill its item only when the
/// integration head (`head`, its entries by path) holds the case as the owner's or the engine's commit brought it
/// ([`owners_case`]); a mutant row only when the integration head holds its golden.
fn plan_specialist(
    git: &caster_io::gitx::Git,
    view: &ProofView,
    at: &KillAt<'_>,
    id: &str,
    tree: &[caster_io::gitx::TreeFile],
    head: &BTreeMap<String, (String, String)>,
    plan: &mut KillPlan,
) -> Result<(), CasterError> {
    let subject = at.subject;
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
    plan.candidates.extend(exam.items.keys().cloned());
    // Whether the integration head holds a file of the subject as it is (mode and blob).
    let at_head = |path: &str| {
        tree.iter()
            .find(|f| f.path == path)
            .is_some_and(|f| head.get(path) == Some(&(f.mode.clone(), f.oid.clone())))
    };
    // Whether the integration head holds a case (`files`, the file or directory `base`) as the subject has it: each
    // file the same and no other file under `base`, so the slice neither changed, added nor dropped one.
    let head_holds = |base: &str, files: &[(String, String)]| {
        let under = format!("{base}/");
        let at = usize::from(head.contains_key(base))
            + head
                .range(under.clone()..)
                .take_while(|(p, _)| p.starts_with(&under))
                .count();
        !files.is_empty() && files.iter().all(|(p, _)| at_head(p)) && at == files.len()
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
    // A rebaselined item's candidate golden stands for its golden directory (§6.5, SP19.d): the judges reading the
    // item must pass the golden the owner's accept would write, never the subject's old one.
    let own = format!("{id}.");
    for (item, run) in at.rebaselined.iter().filter(|(i, _)| i.starts_with(&own)) {
        golden.insert(
            item.clone(),
            Case {
                against: format!("golden/{item}"),
                rebaselined: Some(*run),
                ..Case::default()
            },
        );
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
    let row = |plan: &mut KillPlan, item: &str, d: &ExamItem, c: &Case, expect: KillExpect, weak: Option<String>| {
        plan.items.insert(item.to_string(), d.clone());
        plan.rows.push(KillCase {
            item: item.to_string(),
            against: c.against.clone(),
            expect,
            args: first_scene(d),
            files: c.files.clone(),
            note: c.bad.clone().unwrap_or_default(),
            kills: expect == KillExpect::Fail && weak.is_none(),
            weak: weak.unwrap_or_default(),
            rebaselined_run: c.rebaselined,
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
            row(plan, name, d, c, KillExpect::Pass, None);
        }
        for c in bads {
            let weak = if c.bad.is_none() && head_holds(&format!("{proof}{}", c.against), &c.files) {
                owners_case(git, &view.integration, &c.files, head, &at.merged)?
            } else {
                Some(
                    "the slice brings or changes this known-bad: only one the owner or the engine committed kills"
                        .into(),
                )
            };
            row(plan, name, d, c, KillExpect::Fail, weak);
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
    let operators = operators(git, at.overlay)?;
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
        // A golden of a rebaselined item is its candidate (SP19.d): the mutant is made from the golden the owner's
        // accept would write, and its judge must fail it all the same.
        let candidate = m
            .golden
            .strip_prefix("golden/")
            .and_then(|r| r.split_once('/'))
            .and_then(|(d, _)| at.rebaselined.get(d).filter(|_| d.starts_with(&own)))
            .copied();
        let mut c = Case::new(against.clone());
        c.rebaselined = candidate;
        let within = format!("{proof}{dir}/");
        for f in tree
            .iter()
            .filter(|f| candidate.is_none() && !dir.is_empty() && f.path.starts_with(&within))
        {
            c.add(f, &f.path[within.len()..]);
        }
        let golden_path = format!("{proof}{}", m.golden);
        let mut note = c.bad.clone().unwrap_or_default();
        if candidate.is_none() && !c.files.iter().any(|(p, _)| *p == golden_path) {
            note = format!("its golden {} is not a file at the subject", m.golden);
        }
        let operator = match operator_of(&operators, &m.op) {
            Ok(op) => op,
            Err(why) => {
                if note.is_empty() {
                    let place = if at.allowed {
                        "the would-be merge commit"
                    } else {
                        "the integration head"
                    };
                    note = format!("{why} at {place} {}", sha7(at.overlay));
                }
                String::new()
            }
        };
        // An engine-evidence golden: one the integration head holds, with its whole directory as it is (the judge is
        // given every file of the copy), whose provenance its merge or the owner gave.
        let holds = candidate.is_none()
            && c.bad.is_none()
            && c.files.iter().any(|(p, _)| *p == golden_path)
            && head_holds(&format!("{proof}{dir}"), &c.files);
        let weak = (!holds).then(|| match candidate {
            Some(_) => format!(
                "its golden {} is the candidate of a rebaselined item, which the integration head does not hold yet: \
                 the mutant must fail, and kills nothing",
                m.golden
            ),
            None => format!(
                "its golden {} or a file beside it is not the integration head's: only a mutant of a golden whose \
                 directory the integration head holds as it is kills",
                m.golden
            ),
        });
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
            kills: weak.is_none(),
            weak: weak.unwrap_or_default(),
            rebaselined: None,
            rebaselined_run: candidate,
        });
    }
    Ok(())
}

/// Why a known-bad case whose `files` (subject path, place under `{from}`) the integration head holds as they are
/// kills nothing, or `None` when it may: each file must have been brought to its path on the integration head's
/// first-parent history by a commit no `merged` line names (`merged`: lower case, each a prefix of the commit it
/// names), the owner's own or the engine's (§7.6: a known-bad from the owner or the engine). The newest commit that
/// brought the blob there decides; none found kills nothing.
fn owners_case(
    git: &caster_io::gitx::Git,
    integration: &str,
    files: &[(String, String)],
    head: &BTreeMap<String, (String, String)>,
    merged: &[String],
) -> Result<Option<String>, CasterError> {
    for (path, _) in files {
        let Some((_, oid)) = head.get(path) else {
            return Ok(Some(format!("{path} is not at the integration head")));
        };
        let brought = git
            .first_parent_bringers(integration, oid)?
            .into_iter()
            .find(|(_, to)| to == path)
            .map(|(commit, _)| commit);
        match brought {
            None => {
                return Ok(Some(format!(
                    "no commit of the integration branch is found to bring {path}: only a known-bad the owner or the \
                     engine committed kills"
                )));
            }
            Some(c) if merged.iter().any(|m| c.starts_with(m.as_str())) => {
                return Ok(Some(format!(
                    "{path} came with a merged slice ({}): only a known-bad the owner or the engine committed kills",
                    sha7(&c)
                )));
            }
            Some(_) => {}
        }
    }
    Ok(None)
}

/// The regular files directly under [`MUTATE_DIR`] at `rev`, the commit the overlay takes the instruments from.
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

/// The largest evidence manifest a kill row reads.
const MANIFEST_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The candidate golden job item `src` kept (§6.5, SP19.d): the item it ran, and each file of its evidence directory
/// `@ops/evidence/<ID>/<subject>/<run>/` (its path there, its path under the directory, its bytes), read without
/// following a link and hashed against the run's manifest, which must name this job's slice, step and subject, the
/// run's item and arguments, be a candidate and list at least one file. `Ok(Err(why))` when it cannot be given to a
/// judge: the row is `missing`, its table does not pass, and the merge, which reads the same candidate, writes nothing.
#[allow(clippy::type_complexity)]
fn candidate_files(
    dir: &Path,
    spec: &JobSpec,
    job: &ProofJob,
    src: u32,
) -> Result<Result<(String, Vec<(String, String, Vec<u8>)>), String>, CasterError> {
    let Some(run) = (src as usize)
        .checked_sub(1)
        .and_then(|i| spec.items.get(i))
        .and_then(|i| i.run.as_ref())
    else {
        return Ok(Err(format!("job item {src} runs no item")));
    };
    let item = run.item.clone();
    let read: Option<JobResult> = std::fs::read(caster_state::engine::job_result_path(dir, src))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let Some(p) = read.and_then(|r| r.proof) else {
        return Ok(Err(format!(
            "the run of {item} that keeps its candidate golden has no result"
        )));
    };
    if p.end != RunEnd::Value || p.evidence.is_empty() || p.over_cap {
        return Ok(Err(format!(
            "the run of {item} gave no value and evidence: it kept no candidate golden"
        )));
    }
    let ops = Path::new(&job.ops);
    let name = p
        .evidence
        .strip_prefix(&format!("{EVIDENCE_DIR}/{}/{}/", job.slice, job.subject))
        .filter(|n| plain_part(n));
    let bundle = name.map(|n| ops.join(EVIDENCE_DIR).join(&job.slice).join(&job.subject).join(n));
    let Some(bundle) = bundle.filter(|b| caster_io::fsx::link_below(ops, b).is_none() && caster_io::fsx::real_dir(b))
    else {
        return Ok(Err(format!(
            "the candidate golden of {item} is no evidence directory of this step"
        )));
    };
    let file = bundle.join(MANIFEST_FILE);
    let m: Option<EvidenceManifest> = std::fs::symlink_metadata(&file)
        .ok()
        .filter(|m| m.is_file() && !caster_io::fsx::is_link(m) && m.len() <= MANIFEST_MAX_BYTES)
        .and_then(|_| std::fs::read(&file).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    let Some(m) = m.filter(|m| {
        m.id == job.slice
            && m.step == spec.step
            && m.subject == job.subject
            && m.item == item
            && m.args == run.args
            && m.candidate
            && !m.over_cap
            && !m.files.is_empty()
    }) else {
        return Ok(Err(format!(
            "the manifest of the candidate golden of {item} is not the one this step wrote"
        )));
    };
    let mut out = Vec::new();
    for f in &m.files {
        if !caster_formats::rubric::golden_ok(&f.path) {
            return Ok(Err(format!(
                "{} of the candidate golden of {item} is no path every file system takes as written",
                f.path
            )));
        }
        let path = f.path.split('/').fold(bundle.clone(), |at, part| at.join(part));
        let regular = caster_io::fsx::link_below(&bundle, &path).is_none()
            && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        let bytes = if regular { std::fs::read(&path).ok() } else { None };
        match bytes {
            Some(b) if caster_io::fsx::sha256_hex(&b) == f.sha256.trim() => {
                out.push((format!("{}/{}", p.evidence, f.path), f.path.clone(), b));
            }
            _ => {
                return Ok(Err(format!(
                    "{} of the candidate golden of {item} is not the file its manifest hashed",
                    f.path
                )));
            }
        }
    }
    Ok(Ok((item, out)))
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
    // The case's files: the subject's blobs, or a rebaselined item's candidate golden (SP19.d), whose mutant starts
    // from the file the spec names under the candidate's directory.
    let mut files: Vec<(String, String, Vec<u8>)> = Vec::new();
    match case.rebaselined {
        Some(src) => {
            let (source, kept) = match candidate_files(dir, spec, job, src)? {
                Ok(kept) => kept,
                Err(why) => return missing(why),
            };
            // A mutant row's case is the directory of the spec's golden, as for the subject's goldens.
            let sub = case
                .mutant
                .as_ref()
                .and_then(|m| m.golden.strip_prefix(&format!("golden/{source}/")))
                .and_then(|r| r.rsplit_once('/'))
                .map(|(d, _)| format!("{d}/"))
                .unwrap_or_default();
            for (path, rel, bytes) in kept {
                if let Some(rel) = rel.strip_prefix(&sub) {
                    files.push((path, rel.to_string(), bytes));
                }
            }
            if let Some(m) = &case.mutant
                && !files.iter().any(|(_, rel, _)| *rel == m.replaces)
            {
                return missing(format!(
                    "its golden {} is not a file of the candidate golden of {source}",
                    m.golden
                ));
            }
        }
        None => {
            for (path, rel) in &case.files {
                if !caster_formats::rubric::golden_ok(rel) {
                    return missing(format!("{path} is no path every file system takes as written"));
                }
                let Some(bytes) = git.show_bytes(&job.subject, path)? else {
                    return missing(format!("{path} is not a file at the subject"));
                };
                files.push((path.clone(), rel.clone(), bytes));
            }
        }
    }
    for (path, rel, bytes) in &files {
        if lfs_pointer(bytes) {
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
            .and_then(|mut f| std::io::Write::write_all(&mut f, bytes));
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
        allowed: job.allowed.as_deref(),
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
/// off its threshold; anything else shows nothing. An item is killed when every row of it holds and one of them may
/// kill ([`KillCase::kills`]: a mutant's only by a near miss, [`near_miss`]); every other item of the candidate exams
/// is `unkilled`, and a row that holds but kills nothing says why.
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
    let mut kills: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut fails: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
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
                // Whether the failure kills (§7.6): a known-bad from the owner or the engine, or a mutant of the
                // integration head's golden failed by a near miss.
                if row.ok && case.expect == KillExpect::Fail {
                    let why = if !case.kills {
                        Some(if case.weak.is_empty() {
                            "it may kill nothing".to_string()
                        } else {
                            case.weak.clone()
                        })
                    } else if case.mutant.is_some() {
                        match (def, value) {
                            (Some(def), Some(v)) => near_miss(def, v, kill.bounds.get(&case.item).copied()).err(),
                            _ => Some("its value or its definition is missing".into()),
                        }
                    } else {
                        None
                    };
                    match why {
                        None => {
                            kills.insert(case.item.clone());
                        }
                        Some(why) => row.note = format!("kills nothing: {why}"),
                    }
                }
            }
        }
        if !row.ok && !case.item.is_empty() {
            fails.insert(case.item.clone());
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
    let unkilled: Vec<String> = kill
        .candidates
        .iter()
        .filter(|i| !kills.contains(*i) || fails.contains(*i))
        .cloned()
        .collect();
    let held = t.rows.iter().filter(|r| r.ok).count();
    let mut lines = vec![format!("kill table: {held} of {} rows hold", t.rows.len())];
    if !unkilled.is_empty() {
        lines.push(format!("unkilled (their passes never prove): {}", unkilled.join(", ")));
    }
    // A job planned before kills were judged (no instruments digest, no candidates) says nothing of them.
    t.unkilled = (!kill.instruments.is_empty()).then_some(unkilled);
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
    let table = kill_table(rec, spec, results);
    let receipt = if job.runs.is_empty() && job.kill.is_some() {
        None
    } else {
        let (mut receipt, lines) = receipt(rec, spec, results)?;
        receipt.unkilled = Some(unkilled_runs(job, table.as_ref().map(|(t, _)| t)));
        Some((receipt, lines))
    };
    Ok((receipt, table))
}

/// The items of the receipt's runs no kill table killed (§7.6, lock 5 of §7.7), sorted: for each, the newest table
/// that judged it at the definition, threshold bound and instruments it ran with decides, the step's own `own` first
/// (its kill plan holds the item as the job runs it), then the earlier ones the step's start read ([`prior_kills`]).
pub(crate) fn unkilled_runs(job: &ProofJob, own: Option<&KillTable>) -> Vec<String> {
    let plan = job.kill.as_ref();
    let mut out: Vec<String> = Vec::new();
    for pl in &job.runs {
        if pl.item.is_empty() || out.contains(&pl.item) {
            continue;
        }
        // The own table decides an item it planned with no row too (a candidate whose cases are gone): unkilled.
        let judged_here = plan.zip(own).is_some_and(|(k, _)| {
            !k.instruments.is_empty()
                && k.instruments == job.instruments
                && match k.items.get(&pl.item) {
                    Some(d) => job.items.get(&pl.item) == Some(d) && k.bounds.get(&pl.item) == job.bounds.get(&pl.item),
                    None => k.candidates.contains(&pl.item),
                }
        });
        let killed = if judged_here {
            own.and_then(|t| t.unkilled.as_ref())
                .is_some_and(|u| !u.contains(&pl.item))
        } else {
            job.killed.contains(&pl.item)
        };
        if !killed {
            out.push(pl.item.clone());
        }
    }
    out.sort();
    out
}

/// The items of `job`'s runs an earlier kill table that counts killed (§7.6): the newest `ratchet.ran` (in ledger
/// order) backed by its done proof step ([`caster_state::proof::KillTables`]) whose step's `job.json` (pinned by the
/// record's digest) plans the item with the same definition and threshold bound, under the same instruments
/// ([`instruments_digest`]), decides: killed unless its `unkilled` names it. A table recorded before kills were judged
/// (no `unkilled`), or whose job does not read, decides nothing. Lane code can write the ledger, the step records and
/// the job directories (§7.9): this raises the bar, it does not close it.
fn prior_kills(ops: &Path, job: &ProofJob) -> Vec<String> {
    let mut f = caster_io::ledger::Filter::default();
    f.kinds = vec!["ratchet.ran".into()];
    let Ok(lines) = caster_io::ledger::Ledger::open(ops).and_then(|l| l.read(&f)) else {
        return Vec::new();
    };
    let Ok(steps) = caster_io::opsfs::read_steps_checked(ops) else {
        return Vec::new();
    };
    let counted = caster_state::proof::KillTables::index(&lines, &steps);
    let mut open: Vec<&String> = job.items.keys().collect();
    let mut killed: Vec<String> = Vec::new();
    for line in lines.iter().rev() {
        if open.is_empty() {
            break;
        }
        let caster_contracts::ledger::Event::RatchetRan(t) = &line.event else {
            continue;
        };
        let Some(unkilled) = t.unkilled.as_ref() else {
            continue;
        };
        if !counted.of(&t.id).contains(t) || !plain_part(&t.step) {
            continue;
        }
        let Some(plan) = caster_state::engine::read_step(ops, &t.step)
            .and_then(|r| r.job)
            .and_then(|j| jobs::load_spec(&caster_state::engine::job_dir(ops, &t.step), &j.digest).ok())
            .filter(|spec| spec.step == t.step)
            .and_then(|spec| spec.proof)
            .and_then(|p| p.kill)
        else {
            continue;
        };
        if plan.instruments.is_empty() || plan.instruments != job.instruments {
            continue;
        }
        // A table that planned the item as a candidate with no row decides it too: unkilled (fails closed).
        open.retain(|item| {
            let same = match plan.items.get(*item) {
                Some(d) => job.items.get(*item) == Some(d) && plan.bounds.get(*item) == job.bounds.get(*item),
                None => plan.candidates.contains(*item),
            };
            if same && plan.items.contains_key(*item) && !unkilled.contains(*item) {
                killed.push((*item).clone());
            }
            !same
        });
    }
    killed.sort();
    killed
}

/// The digest of every entry of `tree` under the `instrument_paths` of `proof` (mode, object name and path, in the
/// tree's order): the instruments, their tool chains and the mutant operators a step runs. Two steps judged a kill
/// under the same instruments when their digests are equal.
pub fn instruments_digest(proof: &ProofSection, tree: &[caster_io::gitx::TreeFile]) -> String {
    let paths: Vec<String> = tree.iter().map(|f| f.path.clone()).collect();
    let held: std::collections::BTreeSet<String> = caster_state::proof::under_instruments(proof, &paths)
        .into_iter()
        .collect();
    let mut text = String::new();
    for f in tree.iter().filter(|f| held.contains(&f.path)) {
        text.push_str(&format!("{} {} {}\n", f.mode, f.oid, f.path));
    }
    caster_io::fsx::sha256_hex(text.as_bytes())
}

/// Why `value`, which fails `def`'s threshold (`bound` its `threshold_from` value), fails it by no near miss (§7.6),
/// or `Ok` when it is near: beyond the threshold by at most the threshold's own distance from zero, so up to twice a
/// lower-is-tighter threshold, down to half a higher-is-tighter one, and within one band width outside a band. A
/// threshold of zero or a band of no width has no near miss: only a known-bad kills its item.
pub(crate) fn near_miss(def: &ExamItem, value: f64, bound: Option<f64>) -> Result<(), String> {
    let mut metrics = def.threshold.iter();
    let (Some((metric, t)), None) = (metrics.next(), metrics.next()) else {
        return Err("its threshold names no one metric".into());
    };
    if !value.is_finite() {
        return Err(format!("far: {metric} is not a finite number"));
    }
    if let (Some(min), Some(max)) = (t.min, t.max) {
        let w = max - min;
        if !(w > 0.0 && w.is_finite()) {
            return Err(format!("far: the band {min} to {max} has no width, so no near miss"));
        }
        return if (value >= min - w && value < min) || (value > max && value <= max + w) {
            Ok(())
        } else {
            Err(format!(
                "far: {metric} {value} is more than one band width ({w}) outside {min} to {max}"
            ))
        };
    }
    let Some(b) = bound.or(t.value).filter(|b| b.is_finite()) else {
        return Err("its threshold has no value".into());
    };
    let d = b.abs();
    if d == 0.0 {
        return Err(format!("far: {metric}'s threshold is 0, which has no near miss"));
    }
    match t.direction {
        Some(caster_contracts::proof::ThresholdDirection::LowerIsTighter) => {
            if value > b && value <= b + d {
                Ok(())
            } else {
                Err(format!(
                    "far: {metric} {value} is beyond {}, the threshold {b} and its own distance again",
                    b + d
                ))
            }
        }
        Some(caster_contracts::proof::ThresholdDirection::HigherIsTighter) => {
            if value < b && value >= b - d / 2.0 {
                Ok(())
            } else {
                Err(format!(
                    "far: {metric} {value} is below {}, the threshold {b} less half its own distance",
                    b - d / 2.0
                ))
            }
        }
        _ => Err("its threshold has no direction".into()),
    }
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
            report: false,
            preparation: false,
            regression: false,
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

    /// A specialist's own preparation (§6.2): an unarmed run the selection marks counts toward no label, its line
    /// marked and its note saying so, and a receipt with nothing else to judge is `claimed`; with a covering run that
    /// passed it is `passed`. A marked run that ran anyway is judged as any other, and an unarmed run the selection
    /// did not mark still fails.
    #[test]
    fn proof_receipt_counts_no_unarmed_run_of_own_preparation() {
        let mut job = ProofJob {
            slice: "A0-S3".into(),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            covered: false,
            ..ProofJob::default()
        };
        for name in ["a.pass", "a.ran"] {
            job.items.insert(name.into(), item(Some(2.0)));
        }
        let preparing = |item: &str, n: Option<u32>, result: ItemResult, note: &str| {
            let mut p = planned(item, n, result, note);
            p.preparation = true;
            p
        };
        job.runs = vec![
            preparing(
                "a.capture",
                None,
                ItemResult::NotArmed,
                "not armed: it takes {scene} and has no scenes",
            ),
            preparing("a.golden", None, ItemResult::NotArmed, "not armed: it has no arguments"),
        ];
        let mut fp = ran(1, RunEnd::Missing, None, "");
        fp.proof.as_mut().unwrap().fingerprint = Some(Fingerprint::default());
        let results = vec![
            fp,
            ran(2, RunEnd::Value, Some(2.5), ""),
            ran(3, RunEnd::Value, Some(1.0), ""),
        ];
        let mut rec = StepRecord::default();
        rec.step = "20260101-0001-proof-A0-S3".into();
        let spec = |job: &ProofJob| JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        let (r, lines) = receipt(&rec, &spec(&job), &results).unwrap();
        assert_eq!(r.label, ReceiptLabel::Claimed, "{r:#?}");
        let got: Vec<(&str, ItemResult, bool)> = r
            .items
            .iter()
            .map(|i| (i.item.as_str(), i.result, i.preparation))
            .collect();
        assert_eq!(
            got,
            [
                ("a.capture", ItemResult::NotArmed, true),
                ("a.golden", ItemResult::NotArmed, true),
            ]
        );
        assert!(
            r.items[1]
                .note
                .starts_with("not armed: it has no arguments (its specialist's own preparation"),
            "{}",
            r.items[1].note
        );
        assert!(
            lines[0].starts_with("claimed: 0 of 0 proof runs passed")
                && lines[0].ends_with("; 2 runs not armed yet in their specialist's own preparation"),
            "{lines:#?}"
        );
        assert_eq!(lines.len(), 3, "each unarmed run is shown: {lines:#?}");

        // Beside a covering run that passed, the receipt is `passed`.
        job.covered = true;
        job.runs.push(planned("a.pass", Some(2), ItemResult::Missing, ""));
        assert_eq!(
            receipt(&rec, &spec(&job), &results).unwrap().0.label,
            ReceiptLabel::Passed
        );
        // A marked run that ran is judged: its value misses the threshold, so the receipt fails, unmarked.
        job.runs.push(preparing("a.ran", Some(3), ItemResult::Missing, ""));
        let (r, _) = receipt(&rec, &spec(&job), &results).unwrap();
        assert_eq!(r.label, ReceiptLabel::Failed);
        assert_eq!((r.items[3].result, r.items[3].preparation), (ItemResult::Fail, false));
        // An unarmed run the selection did not mark fails as ever.
        job.runs.truncate(3);
        job.runs.push(planned(
            "a.other",
            None,
            ItemResult::NotArmed,
            "not armed: it has no threshold",
        ));
        let (r, _) = receipt(&rec, &spec(&job), &results).unwrap();
        assert_eq!(r.label, ReceiptLabel::Failed);
        assert!(!r.items[3].preparation);
    }

    /// `caster_core::proof::armed`, which the selection reads to mark a preparation's runs, gives the answer of the
    /// runner's `not_armed` (`caster_formats::exam::not_armed`) for every shape of item.
    #[test]
    fn proof_armed_rule_matches_the_runner() {
        let mut threshold = caster_contracts::proof::ExamThreshold::default();
        threshold.value = Some(1.0);
        threshold.direction = Some(caster_contracts::proof::ThresholdDirection::LowerIsTighter);
        for args in [
            "",
            "  ",
            "--out {out}",
            "--scene {scene} --out {out}",
            "--from {from} --out {out}",
        ] {
            for with_threshold in [false, true] {
                for scenes in [&[][..], &["one"][..]] {
                    let mut i = ExamItem::default();
                    i.args = args.into();
                    if with_threshold {
                        i.threshold.insert("score".into(), threshold.clone());
                    }
                    i.scenes = scenes.iter().map(|s| s.to_string()).collect();
                    assert_eq!(
                        caster_state::proof::armed(&i),
                        caster_flow::proof::not_armed(&i).is_none(),
                        "{args:?} threshold {with_threshold} scenes {scenes:?}"
                    );
                }
            }
        }
    }

    /// Debt over existing work (§6.2): a failing regression run passes as debt only within its entry (every failing
    /// path listed there, or a value no worse than the recorded one); a run beyond it, a run with no entry, a run
    /// listing no paths against a per-path entry and a class-required run stay failed.
    #[test]
    fn proof_debt_excuses_only_regression_runs_within_it() {
        let mut job = ProofJob {
            slice: "G1-S1".into(),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            covered: true,
            ..ProofJob::default()
        };
        let names = ["a.old", "a.new", "a.class", "a.same", "a.worse", "a.nopaths", "a.none"];
        for name in names {
            job.items.insert(name.into(), item(Some(2.0)));
        }
        let entry = |item: &str, value: Option<f64>, failing: &[&str]| {
            let mut e = DebtEntry::default();
            e.item = item.into();
            e.value = value;
            e.failing = failing.iter().map(|p| p.to_string()).collect();
            e
        };
        job.debt = vec![
            entry("a.old", Some(1.0), &["src/x.txt", "src/y.txt"]),
            entry("a.new", Some(1.0), &["src/x.txt"]),
            entry("a.class", Some(1.0), &[]),
            entry("a.same", Some(1.0), &[]),
            entry("a.worse", Some(1.0), &[]),
            entry("a.nopaths", Some(1.0), &["src/x.txt"]),
        ];
        job.runs = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut pl = planned(name, Some(u32::try_from(i).unwrap() + 2), ItemResult::Missing, "");
                pl.regression = *name != "a.class";
                pl
            })
            .collect();
        let failing = |n: u32, value: f64, paths: &[&str]| {
            let mut r = ran(n, RunEnd::Value, Some(value), "");
            r.proof.as_mut().unwrap().failing = paths.iter().map(|p| p.to_string()).collect();
            r
        };
        let mut fp = ran(1, RunEnd::Missing, None, "");
        fp.proof.as_mut().unwrap().fingerprint = Some(Fingerprint::default());
        let results = vec![
            fp,
            failing(2, 1.0, &["src/y.txt"]),
            failing(3, 1.0, &["src/x.txt", "src/z.txt"]),
            failing(4, 1.0, &[]),
            failing(5, 1.5, &[]),
            failing(6, 0.5, &[]),
            failing(7, 1.0, &[]),
            failing(8, 1.0, &[]),
        ];
        let spec = JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        let mut rec = StepRecord::default();
        rec.step = "20260101-0001-proof-G1-S1".into();
        let (r, _) = receipt(&rec, &spec, &results).unwrap();
        let got: Vec<(&str, ItemResult)> = r.items.iter().map(|i| (i.item.as_str(), i.result)).collect();
        assert_eq!(
            got,
            [
                ("a.old", ItemResult::Pass),
                ("a.new", ItemResult::Fail),
                ("a.class", ItemResult::Fail),
                ("a.same", ItemResult::Pass),
                ("a.worse", ItemResult::Fail),
                ("a.nopaths", ItemResult::Fail),
                ("a.none", ItemResult::Fail),
            ]
        );
        let file = format!("specialists/a/proof/debt.toml@{}", "a".repeat(8));
        assert_eq!(r.items[0].debt, file);
        assert!(r.items[0].note.contains("within the debt"), "{}", r.items[0].note);
        assert!(r.items[1].debt.is_empty());
        assert!(r.items[1].note.contains("new debt beyond"), "{}", r.items[1].note);
        assert!(r.items[1].note.contains("failing src/z.txt"), "{}", r.items[1].note);
        assert!(!r.items[2].note.contains("debt"), "{}", r.items[2].note);
        assert!(
            r.items[4].note.contains("0.5, worse than the 1 it records"),
            "{}",
            r.items[4].note
        );
        assert!(
            r.items[5].note.contains("lists no failing paths"),
            "{}",
            r.items[5].note
        );
        assert_eq!(r.items[6].note, "score 1, at least 2", "no entry: no word of debt");
        assert_eq!(r.label, ReceiptLabel::Failed);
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

    /// An item with one metric: a value and a direction, or a band.
    fn bounded(value: Option<f64>, lower: bool, band: Option<(f64, f64)>) -> ExamItem {
        let mut i = ExamItem::default();
        let mut t = caster_contracts::proof::ExamThreshold::default();
        t.value = value;
        t.direction = Some(if lower {
            caster_contracts::proof::ThresholdDirection::LowerIsTighter
        } else {
            caster_contracts::proof::ThresholdDirection::HigherIsTighter
        });
        if let Some((min, max)) = band {
            t.direction = None;
            t.min = Some(min);
            t.max = Some(max);
        }
        i.threshold.insert("score".into(), t);
        i
    }

    #[test]
    fn kill_near_miss_is_the_thresholds_own_distance() {
        // Lower is tighter, at most 2 passes: a failing value up to 4 is near, past it far.
        let lower = bounded(Some(2.0), true, None);
        assert!(near_miss(&lower, 2.5, None).is_ok());
        assert!(near_miss(&lower, 4.0, None).is_ok());
        let far = near_miss(&lower, 4.5, None).unwrap_err();
        assert!(far.starts_with("far: score 4.5 is beyond 4"), "{far}");
        // The bound threshold_from gave is the threshold.
        assert!(near_miss(&lower, 9.0, Some(5.0)).is_ok());
        assert!(near_miss(&lower, 11.0, Some(5.0)).is_err());
        // Higher is tighter, at least 2 passes: down to 1 is near.
        let higher = bounded(Some(2.0), false, None);
        assert!(near_miss(&higher, 1.5, None).is_ok());
        assert!(near_miss(&higher, 1.0, None).is_ok());
        assert!(
            near_miss(&higher, 0.9, None)
                .unwrap_err()
                .starts_with("far: score 0.9 is below 1")
        );
        // A negative threshold measures its distance from zero: at most -4 passes, up to 0 is near.
        let negative = bounded(Some(-4.0), true, None);
        assert!(near_miss(&negative, -1.0, None).is_ok());
        assert!(near_miss(&negative, 0.5, None).is_err());
        let negative = bounded(Some(-4.0), false, None);
        assert!(near_miss(&negative, -6.0, None).is_ok());
        assert!(near_miss(&negative, -6.5, None).is_err());
        // A threshold of zero has no near miss.
        let zero = bounded(Some(0.0), true, None);
        assert!(near_miss(&zero, 0.1, None).unwrap_err().contains("threshold is 0"));
        // A band from 1 to 3 (width 2): from -1 below it to 5 above it is near.
        let band = bounded(None, true, Some((1.0, 3.0)));
        assert!(near_miss(&band, -1.0, None).is_ok());
        assert!(near_miss(&band, 5.0, None).is_ok());
        assert!(near_miss(&band, -1.5, None).is_err());
        assert!(near_miss(&band, 5.5, None).is_err());
        let flat = bounded(None, true, Some((1.0, 1.0)));
        assert!(near_miss(&flat, 1.1, None).unwrap_err().contains("no width"));
        assert!(near_miss(&lower, f64::NAN, None).is_err());
    }

    /// A kill case of `item` against `against` that ran as job item `n`.
    fn case(item: &str, against: &str, expect: KillExpect, n: u32, kills: bool, mutant: bool) -> KillCase {
        KillCase {
            item: item.into(),
            against: against.into(),
            expect,
            n: Some(n),
            kills,
            weak: if kills {
                String::new()
            } else {
                "the slice brings or changes this known-bad".into()
            },
            mutant: mutant.then(MutantPlan::default),
            ..KillCase::default()
        }
    }

    #[test]
    fn kill_table_kills_only_by_trusted_sources_and_near_mutants() {
        let mut job = ProofJob {
            slice: "G1-S1".into(),
            integration: "a".repeat(40),
            lane_head: "b".repeat(40),
            subject: "c".repeat(40),
            instruments: "d".repeat(64),
            ..ProofJob::default()
        };
        let mut kill = KillPlan {
            exams: vec!["specialists/a/proof/exam.toml".into()],
            candidates: ["a.bad", "a.far", "a.near", "a.owned", "a.shot", "a.weak"]
                .map(String::from)
                .to_vec(),
            instruments: job.instruments.clone(),
            ..KillPlan::default()
        };
        for name in ["a.bad", "a.far", "a.near", "a.owned", "a.weak"] {
            kill.items.insert(name.into(), bounded(Some(2.0), true, None));
        }
        kill.rows = vec![
            case("a.owned", "known-bad/a.owned/x", KillExpect::Fail, 2, true, false),
            case("a.weak", "known-bad/a.weak/x", KillExpect::Fail, 3, false, false),
            case("a.near", "mutants.toml#1", KillExpect::Fail, 4, true, true),
            case("a.far", "mutants.toml#2", KillExpect::Fail, 5, true, true),
            case("a.bad", "golden/a.shot", KillExpect::Pass, 6, false, false),
            case("a.bad", "known-bad/a.bad/x", KillExpect::Fail, 7, true, false),
        ];
        job.kill = Some(kill);
        let results = vec![
            ran(2, RunEnd::Value, Some(9.0), ""),
            ran(3, RunEnd::Value, Some(9.0), ""),
            ran(4, RunEnd::Value, Some(3.5), ""),
            ran(5, RunEnd::Value, Some(9.0), ""),
            ran(6, RunEnd::Value, Some(3.0), ""),
            ran(7, RunEnd::Value, Some(9.0), ""),
        ];
        let spec = JobSpec {
            proof: Some(job.clone()),
            ..JobSpec::default()
        };
        let mut rec = StepRecord::default();
        rec.step = "20260101-0001-proof-G1-S1".into();
        let (t, lines) = kill_table(&rec, &spec, &results).unwrap();
        // The owner's known-bad and the near mutant kill; the slice's known-bad and the far mutant hold but kill
        // nothing; an item whose golden fails is unkilled whatever its known-bad does; the producer has no row.
        assert_eq!(
            t.unkilled.as_deref(),
            Some(&["a.bad", "a.far", "a.shot", "a.weak"].map(String::from)[..])
        );
        let notes: Vec<(&str, bool, &str)> = t
            .rows
            .iter()
            .map(|r| (r.item.as_str(), r.ok, r.note.as_str()))
            .collect();
        assert_eq!(notes[0], ("a.owned", true, ""));
        assert_eq!(
            notes[1],
            (
                "a.weak",
                true,
                "kills nothing: the slice brings or changes this known-bad"
            )
        );
        assert_eq!(notes[2], ("a.near", true, ""));
        assert!(
            notes[3].1 && notes[3].2.starts_with("kills nothing: far: score 9 is beyond 4"),
            "{notes:#?}"
        );
        assert!(!t.rows[4].ok, "{notes:#?}");
        assert!(
            lines
                .iter()
                .any(|l| l == "unkilled (their passes never prove): a.bad, a.far, a.shot, a.weak")
        );

        // The receipt's runs at the same definitions take the table's verdict; one at another definition or under
        // other instruments takes the earlier tables' (`killed`), here none.
        job.runs = vec![
            planned("a.owned", Some(8), ItemResult::Missing, ""),
            planned("a.near", Some(9), ItemResult::Missing, ""),
            planned("a.weak", Some(10), ItemResult::Missing, ""),
            planned("a.other", Some(11), ItemResult::Missing, ""),
        ];
        for name in ["a.owned", "a.weak", "a.other"] {
            job.items.insert(name.into(), bounded(Some(2.0), true, None));
        }
        job.items.insert("a.near".into(), bounded(Some(3.0), true, None));
        assert_eq!(unkilled_runs(&job, Some(&t)), ["a.near", "a.other", "a.weak"]);
        job.killed = vec!["a.near".into(), "a.other".into()];
        assert_eq!(unkilled_runs(&job, Some(&t)), ["a.weak"]);
        job.instruments = "e".repeat(64);
        assert_eq!(
            unkilled_runs(&job, Some(&t)),
            ["a.owned", "a.weak"],
            "under other instruments the table judged nothing these runs measure"
        );
        assert_eq!(unkilled_runs(&job, None), ["a.owned", "a.weak"]);
    }
}
