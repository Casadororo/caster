//! Cost, calibration and the budget (architecture §13).

pub mod pace;

use caster_contracts::economy::{Budget, BudgetCfg, Calibration, CostWeights, QuotaPoint, TokenUsage, Usage};
use chrono::{DateTime, Utc};

/// `in + cw * w.cache_write + cr * w.cache_read + out * w.output`, in input-token units.
pub fn cost_eq(_u: &TokenUsage, _w: &CostWeights) -> f64 {
    todo!("F1")
}

/// Least squares of window percent on `cost_eq`, from `(cost_eq, window %)` points; reports `n` and `r2`.
pub fn calibrate(_points: &[(f64, f64)]) -> Calibration {
    todo!("F1")
}

/// The budget verdict from the current usage, the quota history and the calibration.
pub fn budget(
    _usage: &[Usage],
    _history: &[QuotaPoint],
    _cal: &Calibration,
    _cfg: &BudgetCfg,
    _now: DateTime<Utc>,
) -> Budget {
    todo!("F1")
}
