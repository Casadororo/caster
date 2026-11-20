//! Quota, cost and budget (architecture §13). The functions live in caster-core (`economy`) and the readers
//! in caster-claude and caster-exec; these are the shared data.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One quota window of one provider (the cockpit's shape).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Window {
    /// For example `5h` or `7d`.
    pub label: String,
    /// Percent used, 0 to 100.
    pub used: f64,
    pub resets: Option<DateTime<Utc>>,
}

/// One quota reading of one provider. Numbers only: never a token or a header.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Usage {
    /// The provider, for example `claude` or an executor name.
    pub provider: String,
    pub windows: Vec<Window>,
    /// When this reading was taken (it may be an older cached one).
    pub read_at: DateTime<Utc>,
    /// Why the reading is stale or missing, as a fixed string ("http 429").
    pub note: Option<String>,
    /// True when the reading came from the cache because a fresh read failed.
    pub stale: bool,
}

/// One past reading: (window label, percent used) pairs (the cockpit's history line).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuotaPoint {
    pub source: String,
    pub at: DateTime<Utc>,
    pub windows: Vec<(String, f64)>,
}

/// Token counts of one message, agent or slice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TokenUsage {
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl TokenUsage {
    pub fn new(input: u64, cache_write: u64, cache_read: u64, output: u64) -> Self {
        Self {
            input,
            cache_write,
            cache_read,
            output,
        }
    }

    /// Adds another usage to this one.
    pub fn add(&mut self, o: &TokenUsage) {
        self.input += o.input;
        self.cache_write += o.cache_write;
        self.cache_read += o.cache_read;
        self.output += o.output;
    }

    /// A token usage object in any of the common spellings: `input_tokens`/`output_tokens` with
    /// `cache_read_input_tokens` and `cache_creation_input_tokens`, `prompt_tokens`/`completion_tokens` with
    /// `prompt_tokens_details.cached_tokens`, or `cached_input_tokens`. `input` is the uncached input. `None` when
    /// the object has neither an input nor an output count. The one parser of the stream readers (caster-formats)
    /// and the headless steps (caster-claude).
    pub fn from_value(v: &Value) -> Option<TokenUsage> {
        let n = |k: &str| v.get(k).and_then(Value::as_u64);
        let output = n("output_tokens").or_else(|| n("completion_tokens"));
        let input = n("input_tokens").or_else(|| n("prompt_tokens"));
        if output.is_none() && input.is_none() {
            return None;
        }
        let cache_write = n("cache_creation_input_tokens").unwrap_or(0);
        let explicit_read = n("cache_read_input_tokens");
        let included_read = n("cached_input_tokens").or_else(|| {
            v.get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
        });
        let input = input.unwrap_or(0);
        let (input, cache_read) = match (explicit_read, included_read) {
            (Some(r), _) => (input, r),
            (None, Some(r)) => (input.saturating_sub(r), r),
            (None, None) => (input, 0),
        };
        Some(TokenUsage::new(input, cache_write, cache_read, output.unwrap_or(0)))
    }
}

/// `cost_eq` weights relative to input tokens, per model family (user config `[cost_weights.<family>]`).
/// The defaults are the list-price ratios at release time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CostWeights {
    pub input: f64,
    pub cache_write: f64,
    pub cache_read: f64,
    pub output: f64,
}

impl Default for CostWeights {
    fn default() -> Self {
        Self {
            input: 1.0,
            cache_write: 1.25,
            cache_read: 0.1,
            output: 5.0,
        }
    }
}

/// Budget settings of one provider (user config `[budget.<provider>]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BudgetCfg {
    pub window: String,
    /// 0 means uncalibrated; `budget --calibrate` sets it once measured.
    pub window_share_of_week: f64,
    /// Date of that measurement.
    pub measured: String,
}

impl Default for BudgetCfg {
    fn default() -> Self {
        Self {
            window: "5h".into(),
            window_share_of_week: 0.0,
            measured: String::new(),
        }
    }
}

/// One cost row: summed usage per slice, role, category or model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CostRow {
    /// What the row groups by: a slice ID, a role, a category or a model.
    pub key: String,
    pub model: Option<String>,
    pub agents: u32,
    pub usage: TokenUsage,
    pub cost_eq: f64,
}

/// Burn rate and projection of one window (from caster-core's `pace`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Pace {
    pub window: String,
    /// Percent per hour.
    pub burn_per_hour: Option<f64>,
    /// Projected percent at reset.
    pub projected_at_reset: Option<f64>,
    /// `on`, `ahead` or `behind` of an even burn.
    pub label: String,
}

/// The cost model learned from quota deltas against `cost_eq` (least squares).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Calibration {
    pub n: u32,
    pub r2: f64,
    /// Window percent per unit of `cost_eq`.
    pub slope: f64,
    pub intercept: f64,
    /// False below `n = 5` or `r2 = 0.5`; then nothing is guessed.
    pub calibrated: bool,
}

/// The budget verdict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Verdict {
    #[default]
    Go,
    Slow,
    Hold,
}

/// `budget` (`caster.budget/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Budget {
    pub verdict: Verdict,
    /// One line, for example "projected 79 % at reset with one big lane".
    pub reason: String,
    pub window_used_pct: Option<f64>,
    pub resets_in_min: Option<u32>,
    pub pace: Option<Pace>,
    pub calibration: Calibration,
    pub usage: Vec<Usage>,
}

/// `quota` (`caster.quota/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuotaOutput {
    pub usage: Vec<Usage>,
    pub history: Vec<QuotaPoint>,
}
