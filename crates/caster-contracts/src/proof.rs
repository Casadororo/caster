//! A specialist's proof: the exam, `specialists/<id>/proof/exam.toml` (`caster.exam/1`, docs/design/specialists.md
//! §3.3).
//!
//! The exam is read, never written, by caster: a charter slice writes it and the owner's Allow merges it. Its parse
//! is strict (`caster_formats::exam::parse`): every struct here refuses an unknown key (`deny_unknown_fields`), so a
//! typo, or a key a newer caster reads, never drops a constraint silently. What the exam may hold is the lint's
//! (`caster_core::proof::lint`), against the trusted config of the integration head.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The contract name of the exam file.
pub const EXAM_CONTRACT: &str = "caster.exam/1";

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
