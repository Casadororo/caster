//! Pace over quota readings: how fast a window fills, where it lands at its reset, how far into the window we
//! are, and how much of the weekly limit the current 5 h window took. Ported from the cockpit's `limits.rs`
//! with the functions unchanged.

use caster_contracts::economy::{QuotaPoint, Window};
use chrono::{DateTime, Duration, Utc};

/// The length of a window by its label (`5h`, `week…`, `month`).
pub fn window_len(_label: &str) -> Option<Duration> {
    todo!("F1")
}

/// When the window began: its reset minus its length.
pub fn start(_w: &Window) -> Option<DateTime<Utc>> {
    todo!("F1")
}

/// Share of the window's time already gone, 0..=1.
pub fn elapsed(_w: &Window, _now: DateTime<Utc>) -> Option<f64> {
    todo!("F1")
}

/// (when, percent used) for one window of one provider, oldest first, from `since` on.
pub fn series(_h: &[QuotaPoint], _source: &str, _label: &str, _since: DateTime<Utc>) -> Vec<(DateTime<Utc>, f64)> {
    todo!("F1")
}

/// Percentage points per hour over the readings from `now - span` on; `None` with under 15 minutes of
/// readings. A drop (the window reset) restarts the count.
pub fn burn(_s: &[(DateTime<Utc>, f64)], _now: DateTime<Utc>, _span: Duration) -> Option<f64> {
    todo!("F1")
}

/// Where a window lands if the burn holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    /// Percent used at the reset if the burn holds (can pass 100).
    pub at_reset: f64,
    /// When it would reach 100 %, if that comes before the reset.
    pub full_in: Option<Duration>,
}

pub fn project(_w: &Window, _burn: f64, _now: DateTime<Utc>) -> Option<Projection> {
    todo!("F1")
}

/// The weekly percentage the current 5 h window has used, with the time of the stand-in reading when there is
/// none at the window's start.
pub fn week_used_this_window(
    _h: &[QuotaPoint],
    _source: &str,
    _five: &Window,
    _week: &Window,
) -> Option<(f64, Option<DateTime<Utc>>)> {
    todo!("F1")
}

/// The window's fill over its whole length in `n` columns.
pub fn columns(
    _s: &[(DateTime<Utc>, f64)],
    _from: DateTime<Utc>,
    _to: DateTime<Utc>,
    _now: DateTime<Utc>,
    _n: usize,
) -> Vec<Option<f64>> {
    todo!("F1")
}
