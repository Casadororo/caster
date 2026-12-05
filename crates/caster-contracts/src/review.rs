//! Blind review records, `caster.review/1` (architecture §6.6), and the outputs of the review ops.

use clap::ValueEnum;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The contract a reviewer returns in a fenced `json` block.
pub const REVIEW_CONTRACT: &str = "caster.review/1";

/// One blind review of one slice at one commit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Review {
    pub id: String,
    pub sha: String,
    /// The branch or worktree ref the review was taken at; the title reads `(<sha7>, <ref>)`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub r#ref: String,
    /// The reviewer's model.
    pub reviewer: String,
    pub lenses: Vec<LensScore>,
    pub verdict: Verdict,
    /// What the reviewer confirmed against the code.
    pub confirmed: String,
    pub findings: Vec<Finding>,
    /// One verdict per rubric item of the review packet (docs/design/specialists.md §7.8): `review record` requires
    /// exactly one for each item of the packet recorded for the reviewed commit and none for any other, turns a
    /// `fail` into a finding of the item's severity ([`RUBRIC_SOURCE`]) and a `cant_tell` into an owner card. A
    /// `pass` is the reviewer's reading only: it passes no proof item. Empty when the packet has no rubric.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ItemVerdict>,
    /// Notes outside the findings.
    pub also: Vec<String>,
    /// The fix of this review's FIX items (or of a conflict of its merge), when the engine's fix step made one in
    /// the lane (engine §3.2, E3): the merge then takes the lane up to `fixed.sha`. Only the engine sets it
    /// (`caster_merge::review::record_fix`); `review record` drops a reviewer's, and a reviewer's schema leaves it
    /// out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<ReviewFix>,
}

impl Review {
    /// The lane commit the review covers for a merge: the fix's, when the engine's fix step made one, else the
    /// reviewed commit.
    pub fn covered(&self) -> &str {
        self.fixed
            .as_ref()
            .map(|f| f.sha.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(self.sha.trim())
    }
}

/// The engine's fix of a review (E3): the lane commit its fix step ended at, a descendant of the reviewed commit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewFix {
    /// The lane's head after the fix step.
    pub sha: String,
    /// The engine's fix step.
    pub step: String,
}

impl ReviewFix {
    pub fn new(sha: impl Into<String>, step: impl Into<String>) -> Self {
        Self {
            sha: sha.into(),
            step: step.into(),
        }
    }
}

/// The score of one lens, on `review.scale`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LensScore {
    pub name: String,
    pub score: u32,
}

impl LensScore {
    pub fn new(name: impl Into<String>, score: u32) -> Self {
        Self {
            name: name.into(),
            score,
        }
    }
}

/// A review's overall verdict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Verdict {
    Merge,
    MergeWithFixes,
    #[default]
    Rework,
    Diagnose,
}

/// How much a finding matters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum Severity {
    #[default]
    Must,
    Should,
    Nice,
}

/// The [`Finding::source`] of a finding the engine wrote from a proof receipt (docs/design/specialists.md §5.4).
pub const PROOF_SOURCE: &str = "proof";

/// The [`Finding::source`] of a finding `review record` wrote from a reviewer's `fail` on a rubric item
/// (docs/design/specialists.md §7.8).
pub const RUBRIC_SOURCE: &str = "rubric";

/// A reviewer's verdict on one rubric item of its review packet (docs/design/specialists.md §7.8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ItemVerdict {
    /// The rubric item's `id`, as the packet names it.
    pub item: String,
    pub verdict: RubricVerdict,
    /// Why, in one line: what falls short for a `fail`, what the evidence lacks for a `cant_tell`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl ItemVerdict {
    pub fn new(item: impl Into<String>, verdict: RubricVerdict, note: impl Into<String>) -> Self {
        Self {
            item: item.into(),
            verdict,
            note: note.into(),
        }
    }
}

/// What the evidence shows of a rubric question: yes (`pass`), no (`fail`), or nothing either way (`cant_tell`, the
/// no-penalty exit: an owner card, never a finding).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RubricVerdict {
    Pass,
    Fail,
    #[default]
    CantTell,
}

impl RubricVerdict {
    /// The word of the verdict in JSON and in a review's Markdown form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            _ => "cant_tell",
        }
    }
}

/// One finding. `decision` is null until the orchestrator decides it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Finding {
    /// 1-based number within the review.
    pub n: u32,
    pub severity: Severity,
    pub lens: String,
    pub file: String,
    pub line: Option<u32>,
    pub summary: String,
    pub evidence: String,
    pub failure_scenario: String,
    pub fix: String,
    pub decision: Option<Decision>,
    /// Who wrote the finding: empty for the reviewer's own, [`PROOF_SOURCE`] for one `review record` adds from the
    /// failing items of the proof receipt for the reviewed commit (docs/design/specialists.md §5.4), [`RUBRIC_SOURCE`]
    /// for one it adds from a reviewer's `fail` on a rubric item (§7.8). Only caster sets it: `review record` refuses
    /// a reviewer's finding that carries one, and a reviewer's schema leaves it out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// The orchestrator's decision on a finding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DecisionValue {
    #[default]
    Fix,
    /// `no-change` on the command line, `no_change` in JSON; each accepts the other spelling.
    #[serde(alias = "no-change")]
    #[value(alias = "no_change")]
    NoChange,
    Later,
}

/// A decision with its reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Decision {
    pub value: DecisionValue,
    pub reason: String,
}

impl Decision {
    pub fn new(value: DecisionValue, reason: impl Into<String>) -> Self {
        Self {
            value,
            reason: reason.into(),
        }
    }
}

/// `review record` (`caster.review.record/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewRecordOutput {
    pub id: String,
    pub sha: String,
    /// The review file key (`ids.review_key`).
    pub key: String,
    pub path: String,
    pub findings: u32,
    /// Numbers of the findings without a decision.
    pub undecided: Vec<u32>,
}

/// `review decide` (`caster.review.decide/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewDecideOutput {
    pub id: String,
    pub n: u32,
    pub decision: Decision,
    /// Findings still undecided after this one.
    pub undecided: Vec<u32>,
}

/// One row of `review check`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewCheckRow {
    pub id: String,
    pub sha: String,
    pub undecided: Vec<u32>,
    /// The lane HEAD moved after the review's sha (architecture §3.3).
    pub stale: bool,
    pub ok: bool,
}

/// `review check` (`caster.review.check/1`). Exit 10 when any row is not ok.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewCheck {
    pub rows: Vec<ReviewCheckRow>,
    pub ok: bool,
}

/// `review show` (`caster.review.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewShow {
    pub review: Review,
    /// A short digest: scores, verdict and one line per finding (`--digest`).
    pub digest: Option<String>,
}
