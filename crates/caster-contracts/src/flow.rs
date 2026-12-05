//! Briefs, plans, lanes, gates, acceptance, review packets, merges, pushes and workflow scripts
//! (architecture §6.6, §8.2, §8.3).

use crate::report::LaneReport;
use crate::review::{Finding, Severity};
use chrono::{DateTime, Utc};
use clap::ValueEnum;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A brief's mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BriefMode {
    #[default]
    Full,
    Spike,
}

/// One `## Section` of a brief.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefSectionText {
    pub name: String,
    pub body: String,
    /// 1-based line of the heading.
    pub line: u32,
}

/// The kind of a line in a brief's acceptance block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcceptanceKind {
    /// An executable line (untrusted input: BR009 and the merger's policy apply).
    #[default]
    Run,
    /// A test that goes through the real entry point.
    Entry,
    /// A numeric claim the reviewer checks.
    Bar,
    /// An exam item the engine's proof step runs on the work: `<item> [<key>=<value>]...`, the item named
    /// `<specialist>.<name>` and each key a placeholder of its `args` a value may set (docs/design/specialists.md
    /// §7.3; BR010, BR011). Never a command: `accept` skips it.
    Proof,
}

/// One line of a brief's acceptance block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AcceptanceCheck {
    pub kind: AcceptanceKind,
    pub text: String,
    pub line: u32,
}

/// A parsed brief (architecture §6.6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Brief {
    pub id: String,
    pub title: String,
    pub mode: BriefMode,
    /// `claude`; a 0.1 brief may name a removed executor.
    pub executor: String,
    pub effort: String,
    pub sections: Vec<BriefSectionText>,
    pub acceptance: Vec<AcceptanceCheck>,
    /// Paths the slice expects to change (`touches:` in Coordination).
    pub touches: Vec<String>,
    /// Prose words; fenced blocks are excluded.
    pub words: u32,
}

/// One lint finding (`BR001` ... `BR011`, `PLACEHOLDER`, `SECRET`, `PARSE`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LintFinding {
    pub rule: String,
    pub message: String,
    pub line: Option<u32>,
}

impl LintFinding {
    pub fn new(rule: impl Into<String>, message: impl Into<String>, line: Option<u32>) -> Self {
        Self {
            rule: rule.into(),
            message: message.into(),
            line,
        }
    }
}

/// The lint result of one brief.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefLintRow {
    pub id: String,
    pub path: String,
    pub words: u32,
    pub findings: Vec<LintFinding>,
}

/// `brief lint` (`caster.brief.lint/1`). Exit 10 when any brief has findings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefLint {
    pub briefs: Vec<BriefLintRow>,
    pub ok: bool,
}

/// `brief new` (`caster.brief.new/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefNewOutput {
    pub id: String,
    pub path: String,
    pub mode: BriefMode,
}

/// `brief show` (`caster.brief.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefShow {
    pub id: String,
    pub path: String,
    /// The integration-branch commit the brief was read from; none when it is not committed there.
    pub commit: Option<String>,
    pub brief: Brief,
    /// The requested section only (`--section`), or the whole text.
    pub text: String,
}

/// `brief commit` (`caster.brief.commit/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefCommitOutput {
    pub ids: Vec<String>,
    pub sha: String,
    pub subject: String,
}

/// One planned slice (`[[slice]]` in `plan.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PlannedSlice {
    pub id: String,
    pub title: String,
    pub depends: Vec<String>,
    /// `claude`; a 0.1 plan may name a removed executor.
    pub executor: String,
    pub gate: String,
    pub touches: Vec<String>,
    /// The review lenses of this slice, replacing `[review] lenses` in its packet and in the check of its review
    /// (a release review names one lens per reviewer). Empty: the project's lenses.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lenses: Vec<String>,
    /// The specialist class this slice works in (docs/design/specialists.md §4); empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub class: String,
    /// The owner request (`R<n>`) this slice answers; empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub request: String,
    /// What the slice must produce, for its brief (docs/design/specialists.md §6.1, §9.3): a charter slice's, from
    /// the preparation's `goal` on a hire (the need's `purpose` for a Head's slice) or the owner's goal on `charter
    /// open`. The brief step quotes it line by line as data. Empty: none (a plan written before it had none).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub goal: String,
    /// The exam items (`<specialist>.<name>`, of the slice's specialist) whose reference the slice is meant to move
    /// (docs/design/specialists.md §6.5): its proof job runs them in report mode, their results counting toward
    /// nothing and their evidence kept as candidate goldens, and the merge waits for the owner's accept of them.
    /// Empty: none (a plan written before it had none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rebaseline: Vec<String>,
    /// Why intake routed the slice where it did; absent when no routing decided it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<SliceRoute>,
}

/// The routing record of a planned slice: which rule placed it and why (docs/design/specialists.md §4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceRoute {
    pub rule: String,
    pub why: String,
}

/// `plan.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Plan {
    pub slice: Vec<PlannedSlice>,
}

/// `lane plan` (`caster.lane.plan/1`): the exact Agent launch for a slice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LanePlan {
    pub id: String,
    /// `caster:lane`, or `general-purpose` with `--inline`.
    pub agent: String,
    pub prompt: String,
    pub base: String,
    pub picks: Vec<String>,
    pub brief_path: String,
    pub brief_commit: String,
    pub inline: bool,
    /// The surviving worktree a relaunch continues from.
    pub resume: Option<String>,
    pub warnings: Vec<String>,
}

/// The timing of one step (lane setup, gate steps).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepTiming {
    pub name: String,
    pub seconds: f64,
    pub ok: bool,
}

/// `lane setup` (`caster.lane.setup/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneSetupOutput {
    pub dir: String,
    pub id: Option<String>,
    pub steps: Vec<StepTiming>,
    pub linked: Vec<String>,
    pub copied: Vec<String>,
    pub warnings: Vec<String>,
}

/// `lane commit` (`caster.lane.commit/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneCommitOutput {
    pub id: String,
    pub sha: String,
    pub subject: String,
    /// The gate record for the new tree, when one exists.
    pub gate: Option<GateRecord>,
}

/// `lane clean` (`caster.lane.clean/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneCleanOutput {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
    /// The build caches of merged slices (`paths.scratch` dirs, `build/<ID>` and `build/<ID>-*`) removed, or
    /// under `--plan` the ones that would be. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caches: Vec<BuildCache>,
    /// The build caches of merged slices that could not be removed (in use, or a file that cannot be deleted).
    /// Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub caches_kept: Vec<BuildCache>,
    /// The bytes of `caches`.
    #[serde(skip_serializing_if = "is_zero")]
    pub cache_bytes: u64,
}

/// A slice's build cache dir in the main checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BuildCache {
    /// The slice it belongs to.
    pub id: String,
    /// Its path, with forward slashes.
    pub path: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// Why it was kept, for a cache that could not be removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Which gate command ran.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GateMode {
    #[default]
    Full,
    Fast,
}

/// The result of a gate run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GateResult {
    Pass,
    #[default]
    Fail,
}

/// One gate result; `gate.log` holds it as `pass|fail <tree> <full|fast> <seconds> <iso-ts> <verify-sha8>`.
/// A pass counts only for the same tree and the same verify digest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateRecord {
    pub result: GateResult,
    /// `git write-tree` of the index.
    pub tree: String,
    pub mode: GateMode,
    pub seconds: u64,
    pub ts: DateTime<Utc>,
    /// Digest of the verify command string.
    pub verify_sha8: String,
    /// The worktree did not match the index; the record cannot be reused.
    pub dirty: bool,
}

/// `gate run` and `gate wait` (`caster.gate.run/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateRunOutput {
    pub record: Option<GateRecord>,
    /// The detached run's ID while it is still running.
    pub run: Option<String>,
    /// The detached run's log file.
    pub log: Option<String>,
    pub steps: Vec<StepTiming>,
    /// Why this mode and command were chosen (`--explain`).
    pub explain: Vec<String>,
}

/// `gate last` (`caster.gate.last/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateLast {
    pub tree: String,
    pub record: Option<GateRecord>,
}

/// `gate install` and `gate check` (`caster.gate.install/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateInstallOutput {
    pub hooks: Vec<String>,
    pub chained: Vec<String>,
    pub lfs: bool,
    /// For `gate check`: what differs from what `gate install` would write.
    pub findings: Vec<String>,
    pub ok: bool,
}

/// One acceptance line as run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AcceptanceRun {
    pub check: AcceptanceCheck,
    pub exit: Option<i32>,
    pub seconds: f64,
    pub ok: bool,
    /// Why the line was refused before it ran (BR009 or the merger's policy).
    pub denied: Option<String>,
    /// The last lines of output.
    pub tail: String,
}

/// `accept` (`caster.accept/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AcceptanceResult {
    pub id: String,
    pub brief_commit: String,
    pub dir: String,
    pub runs: Vec<AcceptanceRun>,
    pub ok: bool,
}

/// `review packet` (`caster.review.packet/1`): claims only, never opinions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewPacket {
    pub id: String,
    pub sha: String,
    pub base: String,
    pub brief_path: String,
    pub brief_commit: String,
    pub lenses: Vec<String>,
    /// The brief's Goal section, as committed.
    pub goal: String,
    /// The most findings the review may hold (`[review] max_findings`; 0 = no limit).
    pub max_findings: u32,
    /// The integration branch already contains `sha` (`base` equals it): the review covers the whole tree at
    /// `sha`, not a diff.
    pub whole_tree: bool,
    /// The brief was committed after `sha` rather than before it.
    pub brief_after_sha: bool,
    pub claims: Vec<String>,
    pub report: Option<LaneReport>,
    /// The rubric questions the reviewer answers from the evidence (docs/design/specialists.md §7.8): every item of
    /// `specialists/<id>/proof/rubric.toml` as the integration head has it, for the slice's specialist and each
    /// specialist whose exam item its proof runs, so a lane's rubric rewrite is reviewed under the old one.
    pub rubric: Vec<PacketRubricItem>,
    /// The files of the reviewer's evidence copy the packet names (§7.4): the engine's review step passes its staged
    /// copy; empty for a packet built outside the engine.
    pub evidence: Vec<PacketEvidence>,
    /// How many more files the copy holds, each named, with its SHA-256, only by its run's `manifest.json`.
    pub evidence_unlisted: u32,
    /// The selected proof items whose `affected_by` the slice's diff touches, whoever owns them (§5.3).
    pub affected: Vec<PacketAffected>,
    /// Coded warnings (`W_BRIEF_AFTER: ...`), passed to the envelope.
    pub warnings: Vec<String>,
    /// The exact prompt the reviewer must be launched with. Every field above that the reviewer reads is in it.
    pub prompt: String,
    /// SHA-256 of `prompt`, recorded in `<ops>/reviews/<key>.packet.json`.
    pub prompt_sha256: String,
}

/// One rubric question of a review packet (docs/design/specialists.md §7.6, §7.8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PacketRubricItem {
    /// The item's `id` as the rubric writes it (`<specialist>.<name>`).
    pub id: String,
    /// The specialist whose rubric holds it.
    pub specialist: String,
    /// The binary question, text a charter lane wrote: the prompt quotes it as data.
    pub question: String,
    /// What a `no` weighs. An item that names no severity weighs MUST.
    pub severity: Severity,
    /// The golden it is asked against, by its repository path (`specialists/<id>/proof/golden/g2.png`); empty for
    /// none.
    pub golden: String,
}

/// One file of the reviewer's evidence copy a review packet names (docs/design/specialists.md §7.4, fact F-IMG).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PacketEvidence {
    /// Its path in the copy, `/`-separated: `<run>/<file>` for a proof run's (its `manifest.json` included),
    /// `specialists/<id>/proof/<golden>` for a rubric's golden.
    pub path: String,
    /// Its SHA-256 as the engine staged it, lowercase hex.
    pub sha256: String,
    /// One of the at most 12 images the reviewer may open as images.
    pub view: bool,
}

/// A proof item a slice's diff affects (docs/design/specialists.md §5.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PacketAffected {
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The specialist whose exam names it.
    pub specialist: String,
}

/// One slice in `merge plan`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergePlanRow {
    pub id: String,
    pub ready: bool,
    pub blockers: Vec<String>,
    pub commits: Vec<String>,
    /// Protected paths the lane commits touch.
    pub protected: Vec<String>,
}

/// `merge plan` (`caster.merge.plan/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergePlan {
    pub rows: Vec<MergePlanRow>,
}

/// `merge stage` (`caster.merge.stage/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeStage {
    pub id: String,
    pub picked: Vec<String>,
    pub regen_clean: bool,
    /// The findings decided `fix`.
    pub fix_list: Vec<Finding>,
    /// The lane commit the engine's fix step applied the FIX items at (E3), which the staged work includes: the
    /// FIX list is then done, not to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
}

/// `merge finish` (`caster.merge.finish/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeResult {
    pub id: String,
    pub sha: String,
    pub subject: String,
    pub status_line: String,
    pub gate: Option<GateRecord>,
    pub acceptance: Option<AcceptanceResult>,
    /// The rendered review's path, when `review.commit_rendered` is set.
    pub rendered_review: Option<String>,
}

/// `merge abort` (`caster.merge.abort/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeAbort {
    pub id: String,
    pub restored: bool,
}

/// How the origin was found private for a push.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PrivateCheck {
    /// `verify`, `attest` or `off`.
    pub mode: String,
    pub private: bool,
    /// Where the answer came from: `gh`, `cache`, `owner act` or `off`.
    pub via: String,
    pub checked_at: Option<DateTime<Utc>>,
}

/// `push` (`caster.push/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PushResult {
    pub remote: String,
    pub branch: String,
    pub from: String,
    pub to: String,
    pub fast_forward: bool,
    pub private: PrivateCheck,
    /// False with `--plan`.
    pub pushed: bool,
}

/// The workflow script to render.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WorkflowKind {
    #[default]
    Lanes,
    ReviewFix,
}

/// `workflow render` (`caster.workflow.render/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct WorkflowRender {
    pub kind: WorkflowKind,
    pub ids: Vec<String>,
    pub script: String,
    pub out: Option<String>,
}
