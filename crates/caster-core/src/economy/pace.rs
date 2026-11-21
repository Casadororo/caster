//! Pace over quota readings: how fast a window fills, where it lands at its reset, how far into the window we
//! are, and how much of the weekly limit the current 5 h window took. Ported from the legacy terminal UI's
//! `limits.rs` with the functions unchanged.

use caster_contracts::economy::{QuotaPoint, Window};
use chrono::{DateTime, Duration, Utc};

/// The length of a window by its label (`5h`, `week…`, `month`).
pub fn window_len(label: &str) -> Option<Duration> {
    match label {
        "5h" => Some(Duration::hours(5)),
        l if l.starts_with("week") => Some(Duration::days(7)),
        "month" => Some(Duration::days(30)),
        _ => None,
    }
}

/// When the window began: its reset minus its length.
pub fn start(w: &Window) -> Option<DateTime<Utc>> {
    Some(w.resets? - window_len(&w.label)?)
}

/// Share of the window's time already gone, 0..=1.
pub fn elapsed(w: &Window, now: DateTime<Utc>) -> Option<f64> {
    let len = window_len(&w.label)?.num_seconds() as f64;
    let left = (w.resets? - now).num_seconds() as f64;
    Some((1.0 - left / len).clamp(0.0, 1.0))
}

/// (when, percent used) for one window of one provider, oldest first, from `since` on.
pub fn series(h: &[QuotaPoint], source: &str, label: &str, since: DateTime<Utc>) -> Vec<(DateTime<Utc>, f64)> {
    h.iter()
        .filter(|p| p.source == source && p.at >= since)
        .filter_map(|p| p.windows.iter().find(|(l, _)| l == label).map(|(_, u)| (p.at, *u)))
        .collect()
}

/// Percentage points per hour over the readings from `now - span` on; `None` with under 15 minutes of
/// readings. A drop (the window reset) restarts the count.
pub fn burn(s: &[(DateTime<Utc>, f64)], now: DateTime<Utc>, span: Duration) -> Option<f64> {
    let recent: Vec<&(DateTime<Utc>, f64)> = s.iter().filter(|(t, _)| *t >= now - span).collect();
    let from = recent
        .windows(2)
        .rposition(|w| w[1].1 + 0.5 < w[0].1)
        .map_or(0, |i| i + 1);
    let recent = &recent[from..];
    let (first, last) = (recent.first()?, recent.last()?);
    let hours = (last.0 - first.0).num_seconds() as f64 / 3600.0;
    if hours < 0.25 {
        return None;
    }
    Some(((last.1 - first.1) / hours).max(0.0))
}

/// Where a window lands if the burn holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    /// Percent used at the reset if the burn holds (can pass 100).
    pub at_reset: f64,
    /// When it would reach 100 %, if that comes before the reset.
    pub full_in: Option<Duration>,
}

pub fn project(w: &Window, burn: f64, now: DateTime<Utc>) -> Option<Projection> {
    let hours_left = (w.resets? - now).num_seconds().max(0) as f64 / 3600.0;
    let at_reset = w.used + burn * hours_left;
    let full_in = (burn > 0.0 && at_reset >= 100.0)
        .then(|| Duration::seconds(((100.0 - w.used).max(0.0) / burn * 3600.0) as i64));
    Some(Projection { at_reset, full_in })
}

/// The weekly percentage the current 5 h window has used: the week now minus the week at the window's start
/// (the last reading at or before it). Without one, the first reading after the start stands in, and its time
/// is returned so the view can say "since".
pub fn week_used_this_window(
    h: &[QuotaPoint],
    source: &str,
    five: &Window,
    week: &Window,
) -> Option<(f64, Option<DateTime<Utc>>)> {
    let start = start(five)?;
    let s = series(h, source, &week.label, start - Duration::hours(12));
    let (base, since) = match s.iter().rev().find(|(t, _)| *t <= start) {
        Some(b) => (b, None),
        None => {
            let b = s.iter().find(|(t, _)| *t > start)?;
            (b, Some(b.0))
        }
    };
    Some(((week.used - base.1).max(0.0), since))
}

/// The window's fill over its whole length in `n` columns: each column holds the last reading in it, carried
/// forward until now; columns before the first reading or after now are empty.
pub fn columns(
    s: &[(DateTime<Utc>, f64)],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    now: DateTime<Utc>,
    n: usize,
) -> Vec<Option<f64>> {
    if n == 0 || to <= from {
        return vec![];
    }
    let step = (to - from).num_seconds() as f64 / n as f64;
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    let mut cur: Option<f64> = None;
    for c in 0..n {
        let end = from + Duration::seconds((step * (c + 1) as f64) as i64);
        while i < s.len() && s[i].0 < end {
            if s[i].0 >= from {
                cur = Some(s[i].1);
            }
            i += 1;
        }
        let col_start = from + Duration::seconds((step * c as f64) as i64);
        out.push(if col_start > now { None } else { cur });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: i64, m: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap() + Duration::hours(h) + Duration::minutes(m)
    }

    fn point(at: DateTime<Utc>, five: f64, week: f64) -> QuotaPoint {
        let mut p = QuotaPoint::default();
        p.source = "claude".into();
        p.at = at;
        p.windows = vec![("5h".into(), five), ("week".into(), week)];
        p
    }

    fn window(label: &str, used: f64, resets: DateTime<Utc>) -> Window {
        let mut w = Window::default();
        w.label = label.into();
        w.used = used;
        w.resets = Some(resets);
        w
    }

    #[test]
    fn burn_per_hour_restarts_after_a_reset() {
        let s = vec![(t(0, 0), 10.0), (t(1, 0), 30.0), (t(2, 0), 2.0), (t(3, 0), 12.0)];
        assert_eq!(
            burn(&s, t(3, 0), Duration::hours(5)),
            Some(10.0),
            "the drop at 2h restarts"
        );
        assert_eq!(burn(&s[..2], t(1, 0), Duration::hours(5)), Some(20.0));
        assert_eq!(
            burn(&s[..1], t(0, 0), Duration::hours(5)),
            None,
            "one reading is not a rate"
        );
    }

    #[test]
    fn projection_and_time_to_full() {
        let w = window("5h", 40.0, t(4, 0));
        let p = project(&w, 20.0, t(0, 0)).unwrap();
        assert!((p.at_reset - 120.0).abs() < 1e-9);
        assert_eq!(p.full_in, Some(Duration::hours(3)));
        assert!(project(&w, 5.0, t(0, 0)).unwrap().full_in.is_none());
        assert!(
            (elapsed(&w, t(0, 0)).unwrap() - 0.2).abs() < 1e-9,
            "one hour of five gone"
        );
    }

    #[test]
    fn week_share_of_the_five_hour_window() {
        let five = window("5h", 30.0, t(5, 0));
        let week = window("week", 25.0, t(100, 0));
        let h = vec![point(t(-1, 0), 0.0, 20.0), point(t(2, 0), 15.0, 22.0)];
        assert_eq!(week_used_this_window(&h, "claude", &five, &week), Some((5.0, None)));
        let late = vec![point(t(2, 0), 15.0, 22.0)];
        assert_eq!(
            week_used_this_window(&late, "claude", &five, &week),
            Some((3.0, Some(t(2, 0)))),
            "without a reading before the start, the first one after it stands in"
        );
    }

    #[test]
    fn columns_carry_forward_until_now() {
        let s = vec![(t(1, 0), 10.0), (t(3, 0), 30.0)];
        let c = columns(&s, t(0, 0), t(5, 0), t(3, 30), 5);
        assert_eq!(c, vec![None, Some(10.0), Some(10.0), Some(30.0), None]);
    }
}
