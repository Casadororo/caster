//! The lane report a lane ends with (architecture §6.6), and the outputs of `lane report` and `lane show`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Whether the slice's acceptance passed, by the lane's own account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Accepted {
    Yes,
    Partly,
    /// Also the reading of a report that does not say.
    #[default]
    No,
}

/// A lane's final report: at most `report_max_lines` lines of `Key: value`, parsed leniently.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneReport {
    /// The slice ID; omitted in the ledger, where the line's `id` carries it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slice: String,
    pub sha: String,
    pub accepted: Accepted,
    pub changed: Vec<String>,
    pub numbers: Vec<String>,
    pub deviations: Vec<String>,
    pub open: Vec<String>,
    /// The gate line, for example `passed full 3m12s`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gate: String,
}

/// `lane report` (`caster.lane.report/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneReportOutput {
    pub id: String,
    pub report: LaneReport,
    pub recorded: bool,
    /// Keys the parser did not recognise or could not read.
    pub problems: Vec<String>,
}

/// `lane show` (`caster.lane.show/1`): the recorded report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneShow {
    pub id: String,
    pub report: Option<LaneReport>,
    pub recorded_at: Option<chrono::DateTime<chrono::Utc>>,
    pub agent_id: Option<String>,
}
