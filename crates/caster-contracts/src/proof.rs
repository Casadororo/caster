//! A specialist's proof: the exam, `specialists/<id>/proof/exam.toml` (`caster.exam/1`, docs/design/specialists.md
//! §3.3), the receipt of a proof step, the ledger line `proof.ran` (`caster.receipt/1`, §7.3 step 9), and the kill
//! table of a candidate exam, the ledger line `ratchet.ran` (§7.6).
//!
//! The rubric (`rubric.toml`), the mutant specs (`mutants.toml`), the debt over existing work (`debt.toml`, §6.2) and
//! the environment of the goldens (`env.toml`, §6.5) of the same directory are read here too, with no schema: their
//! changes are the ratchet's (§7.6).
//!
//! The exam is read, never written, by caster: a charter slice writes it and the owner's Allow merges it. Its parse
//! is strict (`caster_formats::exam::parse`): every struct here refuses an unknown key (`deny_unknown_fields`), so a
//! typo, or a key a newer caster reads, never drops a constraint silently. What the exam may hold is the lint's
//! (`caster_core::proof::lint`), against the trusted config of the integration head.
//!
//! The receipt is the engine's, never an agent's: what ran on a slice's would-be merge commit, how each run ended,
//! and the label. A line missing a field reads with the field's default, which never passes: an item's `result`
//! defaults to `missing`, the label to `failed`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The contract name of the exam file.
pub const EXAM_CONTRACT: &str = "caster.exam/1";

/// The contract name of a receipt, the ledger line `proof.ran`.
pub const RECEIPT_CONTRACT: &str = "caster.receipt/1";

/// An exam: its items, the class memberships, the regression run and the nightly items.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Exam {
    /// The checks, by item name (`<specialist>.<name>`).
    pub items: BTreeMap<String, ExamItem>,
    /// The items each class of deliverable requires, by the class's name in `caster.toml`.
    pub classes: BTreeMap<String, ExamClass>,
    /// The items run, with these arguments, when a diff touches their `affected_by` but none of their classes.
    pub regression: ExamRegression,
    /// The quiet items: run on the integration head at night, never per slice.
    pub nightly: ExamNightly,
}

/// One check of the exam.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ExamItem {
    /// A producer runs the project and records artifacts; a judge analyzes files. Required.
    pub kind: Option<ExamItemKind>,
    /// What kind of evidence the item gives (§7.2). Required.
    pub tier: Option<ExamTier>,
    /// One line the owner reads.
    pub label: String,
    /// The program the item runs, under `[proof] instrument_paths`; its extension says how it starts.
    pub instrument: String,
    /// Every file of the instrument's tool chain, as path globs under `[proof] instrument_paths`.
    pub uses: Vec<String>,
    /// The data files the item reads (`{input:N}`): protected and outside the measured specialist's `owns`, or a
    /// file another specialist hands to it.
    pub inputs: Vec<String>,
    /// The instrument's arguments: whitespace-separated words, each literal or holding placeholders (`{scene}`,
    /// `{out}`, `{from}`, `{input:N}`, `{seed}`). No quoting and no shell.
    pub args: String,
    /// The values `{scene}` accepts; none yet leaves the item unarmed.
    pub scenes: Vec<String>,
    /// The item whose artifacts this one analyzes (`{from}`).
    pub from: String,
    /// The machine lease the item runs under; none for a headless run.
    pub lease: Option<ExamLease>,
    /// The path globs whose change can move the item's result, whoever owns them.
    pub affected_by: Vec<String>,
    /// The item's pass condition: one metric by name; none yet leaves the item unarmed.
    pub threshold: BTreeMap<String, ExamThreshold>,
    /// A file at the integration head that gives the threshold's value.
    pub threshold_from: Option<ThresholdFrom>,
    /// Never valid: an item has no severity (every required item must pass, and a failure is a MUST finding;
    /// severity stays on rubric items). Read, whatever its value, only so that the lint refuses it by name; the
    /// schema leaves it out, as no exam may hold it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub severity: Option<toml::Value>,
}

/// What an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExamItemKind {
    /// Runs the project and records artifacts.
    Producer,
    /// Analyzes files: another item's artifacts or its inputs.
    Judge,
}

/// The tier of an exam item (§7.2): the program tiers. Rubric questions and the owner's look are not exam items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExamTier {
    Static,
    Metric,
    Baseline,
    Simulation,
}

/// A machine lease (§8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExamLease {
    /// A visible, unminimized window, by day.
    Display,
    /// An idle machine: the item runs only in `[nightly]`.
    Quiet,
}

/// One metric's pass condition: a `value` with a `direction`, or a band `{min, max}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ExamThreshold {
    /// The bound; with `threshold_from`, the file gives it instead.
    pub value: Option<f64>,
    /// Which side of `value` passes.
    pub direction: Option<ThresholdDirection>,
    /// A band's lower end, inclusive.
    pub min: Option<f64>,
    /// A band's upper end, inclusive.
    pub max: Option<f64>,
    /// The receipt that measured the noise floor the value rests on, `<slice>@<sha8>`.
    pub noise_floor: Option<String>,
}

/// Which side of a threshold's value passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ThresholdDirection {
    /// A result at or below the value passes; lowering the value tightens the exam.
    LowerIsTighter,
    /// A result at or above the value passes; raising the value tightens the exam.
    HigherIsTighter,
}

/// A threshold value read from a hand-off file at the integration head, never from the lane's tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ThresholdFrom {
    /// The file, a repository path.
    pub path: String,
    /// A dotted key into it (TOML or JSON) whose value is a number.
    pub key: String,
}

/// `[classes.<name>]`: the items a class of deliverable requires.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ExamClass {
    /// Every one must pass for a deliverable of the class.
    pub required: Vec<String>,
    /// Required items that must also fail on the integration head before the change.
    pub fail_to_pass: Vec<String>,
}

/// `[regression]`: what runs when a diff touches an item's `affected_by` but none of its classes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ExamRegression {
    pub items: Vec<String>,
    /// The values of each settable placeholder (`scene`) the run takes.
    pub args: BTreeMap<String, Vec<String>>,
    /// The minutes the regression run may take; 0 when the exam gives none.
    pub budget_min: u32,
}

/// `[nightly]`: the quiet items.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ExamNightly {
    pub items: Vec<String>,
}

/// A specialist's rubric, `specialists/<id>/proof/rubric.toml` (docs/design/specialists.md §7.6, §7.8): the binary
/// questions the reviewer answers from evidence, one verdict per item. Read strictly (`caster_formats::rubric::parse`,
/// an unknown key is an error); what an item may say is the rubric lint's (`caster_formats::rubric::lint`). A file, not
/// a contract with a schema: nothing but the ratchet and the reviewer's packet reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Rubric {
    /// The items, `[[item]]`, in the file's order.
    pub item: Vec<RubricItem>,
}

/// One rubric item: one binary question of at most 200 characters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct RubricItem {
    /// `<specialist>.<name>`, as an exam item is named; unique in the rubric.
    pub id: String,
    /// The question, which a reviewer answers `pass`, `fail` or `cant_tell` from evidence.
    pub question: String,
    /// What a `fail` weighs: the finding's severity. Required.
    pub severity: Option<RubricSeverity>,
    /// A golden the question is asked against, a path under the specialist's `proof/` directory (`golden/g2.png`);
    /// empty when none.
    pub golden: String,
}

/// The severity of a rubric item's `fail` finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RubricSeverity {
    Must,
    Should,
    Nice,
}

impl RubricSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Must => "must",
            Self::Should => "should",
            Self::Nice => "nice",
        }
    }
}

/// A specialist's mutant specs, `specialists/<id>/proof/mutants.toml` (docs/design/specialists.md §3.3, §7.6): what
/// the Head's operators turn into known-bad artifacts for the kill table. Read strictly
/// (`caster_formats::exam::parse_mutants`); a spec is never removed or retargeted. A file, not a contract with a
/// schema.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Mutants {
    /// The specs, `[[mutant]]`, in the file's order.
    pub mutant: Vec<MutantSpec>,
}

/// One mutant spec: an operator applied to a golden, which the item must then fail.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct MutantSpec {
    /// The exam item the mutant must fail, `<specialist>.<name>`.
    pub item: String,
    /// The operator, a program under `tools/proof/mutate/` by its name without extension.
    pub op: String,
    /// Each operator parameter's range, drawn per run from OS randomness and recorded: `[low, high]`, inclusive.
    pub params: BTreeMap<String, MutantRange>,
    /// The golden the operator starts from, a path under the specialist's `proof/` directory.
    pub golden: String,
}

/// A mutant parameter's range: two integers, or two numbers when either end is not an integer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum MutantRange {
    Int([i64; 2]),
    Float([f64; 2]),
}

/// A specialist's debt over existing work, `specialists/<id>/proof/debt.toml` (docs/design/specialists.md §6.2): what
/// its `[regression] items` failed on the integration head when its first exam with them merged, which the engine
/// measured and committed (`engine.committed`, `commit_kind = "debt"`). A failing regression run of a slice then
/// fails only on new debt; a class-required run stays absolute. Read strictly (`caster_formats::exam::parse_debt`);
/// a slice may only shrink it (the ratchet, §7.6). A file, not a contract with a schema: the engine writes it, and
/// only the engine's proof step and the ratchet read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct Debt {
    /// The integration head the regression items ran on, a full SHA.
    pub measured: String,
    /// The engine's proof step that ran them, by step ID.
    pub step: String,
    /// Each run that failed there, `[[debt]]`, in the job's order.
    pub debt: Vec<DebtEntry>,
}

/// One regression run that failed on the integration head: a value the engine judged off the item's threshold.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct DebtEntry {
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The value each settable placeholder of its `args` took (`scene`): the run's identity besides the item.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, String>,
    /// The value its `result.json` gave. Without `failing`, a later failure counts as this debt only when its value
    /// is no worse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The repository paths its `result.json` listed as failing (`/`-separated), sorted; empty when it listed none.
    /// With them, a later failure counts as this debt only when every path it lists is one of these.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<String>,
}

/// The environment a specialist's goldens were captured in, `specialists/<id>/proof/env.toml` (docs/design/
/// specialists.md §6.5): the fingerprint of the re-measure that captured them, which the engine committed on the
/// owner's accept (`engine.committed`, `commit_kind = "remeasure"`). While a step's fingerprint differs from it, the
/// specialist's baseline items end `env_changed`; a specialist without one has nothing to compare, and its baseline
/// items are judged as every item is. Read strictly (`caster_formats::exam::parse_env`); no slice may create, change or
/// delete it (the ratchet, §7.6). A file, not a contract with a schema.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct GoldenEnv {
    /// The integration head the re-measure ran on, a full SHA.
    pub measured: String,
    /// The engine's proof step that ran it, by step ID.
    pub step: String,
    /// The golden directories it captured again, under the specialist's `proof/` (`golden/<item>`), sorted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub golden: Vec<String>,
    /// The fingerprint the step recorded.
    pub fingerprint: Fingerprint,
}

/// `proof.ran` (`caster.receipt/1`, docs/design/specialists.md §7.3 step 9): one proof step's receipt for one (lane
/// head, integration head) pair. The items ran on the would-be merge commit (`subject`) with their definitions, the
/// trusted paths and the thresholds read at the integration head; the engine compared each value with its threshold
/// itself. Lane code can append a line to the ledger (§7.9), so a receipt counts only with a done `proof` step
/// record of the same slice and lane head, which `step` names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Receipt {
    /// The slice.
    pub id: String,
    /// The proof step that ran it, by step ID.
    pub step: String,
    /// The lane head measured, a full SHA.
    pub lane_head: String,
    /// The integration head the items were read at, a full SHA.
    pub integration: String,
    /// The would-be merge commit the items ran on, a full SHA: no ref names it, and the same pair makes it again.
    pub subject: String,
    /// Each run, in the selection's order (`caster_core::proof::select`): an item can run more than once, with
    /// other arguments.
    pub items: Vec<ReceiptItem>,
    /// What the engine drew for the step.
    pub variation: ProofVariation,
    /// The environment the items ran in.
    pub fingerprint: Fingerprint,
    pub label: ReceiptLabel,
    /// The items of its runs no kill table killed (§7.6, lock 5 of §7.7), sorted: they may fail work, but their passes
    /// are never to count toward a proven label (cut B's; no label reads this yet). An item is killed at the definition
    /// and threshold bound it ran with (and its instrument's files at the head it ran from) by the newest kill table
    /// that counts and judged it so: this step's own, or another slice's. Absent on lines written before the kill table
    /// judged kills.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unkilled: Option<Vec<String>>,
}

/// One run of an item and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReceiptItem {
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The value each settable placeholder of its `args` took (`scene`), by key: the run's identity besides the
    /// item. Empty when it takes none.
    pub args: BTreeMap<String, String>,
    /// The value its `result.json` gave, when one was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    pub result: ItemResult,
    /// Its evidence directory under the ops dir, `/`-separated; empty when it left none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    /// Why it did not pass, in one line, when the engine knows: the value against its threshold, how it crashed,
    /// what kept it from running, or `EVIDENCE_TOO_LARGE: ...`. Words for the owner and the reviewer; `result` is
    /// what counts.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// It ran in report mode: its item is one the slice's plan entry rebaselines (docs/design/specialists.md §6.5),
    /// so its result counts toward nothing (not the label, not a finding) and its evidence is a candidate golden for
    /// the owner's accept. The merge reads the plan entry, never this mark, to know which items wait for the accept.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub report: bool,
    /// It ended `not_armed` in its specialist's own preparation (docs/design/specialists.md §6.2): the slice is a step
    /// `S<n>` of that specialist's charter track an owner act opened, and its exam at the integration head leaves the
    /// item unarmed, so its result counts toward nothing (not the label, not a finding, not a block). The merge
    /// selects again and never reads this mark.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub preparation: bool,
    /// When it passed only as debt over existing work (docs/design/specialists.md §6.2): the `debt.toml` it failed
    /// within, `<path>@<sha8>` of the integration head that holds it; empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub debt: String,
}

/// How a run ended (§7.1): only `pass` passes; a timeout, crash, missing result or unarmed item is a failure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ItemResult {
    /// Its value met the integration head's threshold; or, for a run selected only because the diff touches the
    /// item's `affected_by` (no class, plan class or brief line), it failed within the debt its specialist's
    /// `debt.toml` records at the integration head (docs/design/specialists.md §6.2), which its `debt` names.
    Pass,
    /// Its value missed the threshold, or the engine failed it for its evidence (over `[proof] evidence_cap_mb`:
    /// `EVIDENCE_TOO_LARGE`, in its note).
    Fail,
    /// Its process tree was killed at its timeout.
    Timeout,
    /// It ended with another code than 0, or was killed.
    Crash,
    /// No usable result: no `result.json`, a file it needs still a Git LFS pointer, or no run at all. The default,
    /// so a run recorded without a result never passes.
    #[default]
    Missing,
    /// Nothing ran: the item cannot pass yet (no arguments, no threshold, or `{scene}` with no scenes).
    NotArmed,
    /// Not judged (docs/design/specialists.md §6.5): a baseline item whose specialist's goldens carry another
    /// fingerprint than the step's (its `env.toml` at the integration head), so its value says nothing
    /// until the owner accepts the environment's re-measure. It does not pass and it does not block: the one
    /// deliberate non-gating result, which the merge checks again (a baseline item, a record with another fingerprint)
    /// before it lets one through.
    EnvChanged,
}

impl ItemResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Timeout => "timeout",
            Self::Crash => "crash",
            Self::Missing => "missing",
            Self::NotArmed => "not_armed",
            Self::EnvChanged => "env_changed",
        }
    }
}

/// A receipt's label (§7.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReceiptLabel {
    /// Every selected run passed (a run in report mode counts toward no label).
    Passed,
    /// A run that counts did not pass. The default, so a receipt without a label never passes.
    #[default]
    Failed,
    /// No exam covers the touched paths (or only runs in report mode do), or every run that counts passed but the
    /// `env_changed` ones: a display label, which proves nothing.
    Claimed,
}

impl ReceiptLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Claimed => "claimed",
        }
    }
}

/// What the engine drew for a proof step from OS randomness and recorded (§7.3 step 6). No exam field gives a range,
/// so there is no camera jitter: an item opts in to variation with a `{seed}` placeholder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofVariation {
    /// The seed every run whose `args` take `{seed}` got; absent when none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// The environment a receipt was measured in (§7.3 step 6): the OS build and each `[proof] fingerprint` command's
/// output. `caster_flow::proof::ProofTrees::fingerprint` records it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Fingerprint {
    /// The OS name, kernel version and architecture (`caster_io::proc::os_build`).
    pub os: String,
    /// Each command, in the config's order.
    pub commands: Vec<FingerprintLine>,
}

/// One `[proof] fingerprint` command and what it gave: its output (stdout and stderr, trimmed, secrets redacted, at
/// most 1,000 characters), after `exit <n>: ` when it did not exit 0; `timed out`, or `not found on the proof PATH`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FingerprintLine {
    /// The command as the config writes it.
    pub command: String,
    pub output: String,
}

/// `ratchet.ran` (docs/design/specialists.md §7.6, lock 5 of §7.7): the kill table a proof step ran for a slice that
/// changes a specialist's exam, rubric, known-bads, mutant specs or goldens, or an instrument path. Every armed judge
/// item of the candidate exam (the would-be merge commit's) that reads another item's artifacts (`{from}`) ran against
/// each golden of that item, which it must pass, and each known-bad and mutant of its own, which it must fail: a value
/// the engine judged off its threshold. The instruments and the operators that made the mutants are the integration
/// head's, or, for a slice that changes instrument paths, the would-be merge commit's once the owner's Allow binds its
/// lane head. Lane code can append a line to the ledger (§7.9), so a table counts only with a done `proof` step record
/// of the same slice, lane head and integration head holding its digest (`StepProof::kill_table`), which `step` names.
/// A table passes when every row is `ok`: one with no row passes, since nothing is there to kill.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct KillTable {
    /// The slice.
    pub id: String,
    /// The proof step that ran it, by step ID.
    pub step: String,
    /// The lane head measured, a full SHA.
    pub lane_head: String,
    /// The integration head whose instruments and operators ran (but an allowed change of the slice's), a full SHA.
    pub integration: String,
    /// The would-be merge commit the candidate exams, goldens and known-bads were read at, a full SHA.
    pub subject: String,
    /// The candidate exams, by path (`specialists/<id>/proof/exam.toml`): one per specialist whose proof files the
    /// slice changes and that has an exam at the subject.
    pub exam: Vec<String>,
    /// Each row, in the order they ran.
    pub rows: Vec<KillRow>,
    /// What each mutant was made with: the parameters drawn for this run from OS randomness.
    pub params: Vec<MutantDraw>,
    /// The items of the candidate exams it killed none of, sorted (§7.6, lock 5 of §7.7): their passes are never to
    /// count toward a proven label. An item is killed when every row of it holds and one of them counts as a kill: a
    /// known-bad case the integration head holds as it is, as the owner's or the engine's commit brought it (one a
    /// slice brings or changes kills nothing), or a mutant of a golden whose directory the integration head holds as it
    /// is that the judge fails by a near miss (its value beyond the threshold by at most the threshold's own distance:
    /// up to twice a lower-is-tighter one, down to half a higher-is-tighter one, one band width outside a band; a
    /// threshold of zero or a band of no width has no near miss). Absent on lines written before the kill table judged
    /// kills.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unkilled: Option<Vec<String>>,
}

impl KillTable {
    /// Whether every row is `ok`.
    pub fn passed(&self) -> bool {
        self.rows.iter().all(|r| r.ok)
    }
}

/// One row of a kill table: a judge item against one golden, known-bad or mutant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct KillRow {
    /// The judge item, `<specialist>.<name>`.
    pub item: String,
    /// What it ran against, under the specialist's `proof/` directory: a golden's directory (`golden/<item>`), a
    /// known-bad (`known-bad/<item>/<name>`), or a mutant spec (`mutants.toml#<n>`, the spec's place in the file,
    /// from 1).
    pub against: String,
    /// What the judge must do: pass a golden, fail a known-bad or a mutant.
    pub expect: KillExpect,
    /// The value its `result.json` gave, when one was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The row holds: a golden passed, or a known-bad or mutant failed by a value off the threshold (a timeout, a
    /// crash or a missing result shows nothing, and is not `ok`).
    pub ok: bool,
    /// Why it does not hold, in one line, when the engine knows; for a row that holds but kills nothing (a far
    /// mutant, a known-bad the slice brings), why it kills nothing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// What a kill table row expects of its judge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum KillExpect {
    /// A golden: the judge passes it.
    Pass,
    /// A known-bad or a mutant: the judge fails it.
    #[default]
    Fail,
}

impl KillExpect {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
        }
    }
}

/// The parameters one mutant was made with (`ratchet.ran`'s `params`): drawn per run inside the spec's ranges, an
/// integer range giving an integer and a number range a number, and handed to the operator as `--<name> <value>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MutantDraw {
    /// The row's `against`: `mutants.toml#<n>`.
    pub against: String,
    /// The item the mutant must fail.
    pub item: String,
    /// The operator, by name.
    pub op: String,
    /// The golden it started from, under the specialist's `proof/` directory.
    pub golden: String,
    /// Each parameter's value, as the operator was given it.
    pub values: BTreeMap<String, String>,
}

/// `manifest.json` of one run's evidence, `@ops/evidence/<ID>/<subject>/<run>/` (docs/design/specialists.md §7.4):
/// what the proof worker moved there after the run's process tree ended, each file hashed. Written by the engine's
/// worker only; a reader checks the directory's listing against it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EvidenceManifest {
    /// The slice.
    pub id: String,
    /// The proof step.
    pub step: String,
    /// The would-be merge commit the run measured, a full SHA.
    pub subject: String,
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The run's settable values (`scene`).
    pub args: BTreeMap<String, String>,
    /// The instrument, a repository path, and the SHA-256 of the file that ran (restored from the integration head).
    pub instrument: String,
    pub instrument_sha256: String,
    /// What ran: the program, then its arguments.
    pub argv: Vec<String>,
    /// Every file, `/`-separated under the directory, sorted.
    pub files: Vec<EvidenceFile>,
    /// The bytes of every file together.
    pub bytes: u64,
    /// The files were over `[proof] evidence_cap_mb` and were not kept: only this manifest lists them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub over_cap: bool,
    /// A candidate golden: the run measured the slice's commit in report mode, for an item its plan entry
    /// rebaselines (docs/design/specialists.md §6.5); the owner's accept, not the run, makes it a golden.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub candidate: bool,
}

/// One evidence file of a [`EvidenceManifest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EvidenceFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}
