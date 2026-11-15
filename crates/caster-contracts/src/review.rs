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
    /// Notes outside the findings.
    pub also: Vec<String>,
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
