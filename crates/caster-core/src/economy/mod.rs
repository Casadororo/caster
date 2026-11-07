//! Cost, calibration and the budget (architecture §13).
//!
//! The budget verdict rests on three inputs: the provider's quota readings (the window named by
//! `[budget.<provider>] window`, 5 h by default, and the weekly window), the pace over the readings of the last
//! two hours ([`pace`]), and the cost model ([`calibrate`]). A fresh install is uncalibrated and the verdict then
//! rests on the readings and the pace alone; a calibrated model only adds the cost headroom to the reason.

pub mod pace;

use caster_contracts::economy::{
    Budget, BudgetCfg, Calibration, CostWeights, Pace, QuotaPoint, TokenUsage, Usage, Verdict, Window,
};
use chrono::{DateTime, Duration, Utc};

/// The fewest points a calibration needs.
pub const MIN_POINTS: u32 = 5;
/// The lowest `r2` a calibration needs.
pub const MIN_R2: f64 = 0.5;

/// At or above this percent of the window (or of the week), the verdict is `hold`.
pub const HOLD_AT: f64 = 95.0;
/// At or above this projected percent at the reset, the verdict is `slow`.
pub const SLOW_AT: f64 = 85.0;
/// With no pace yet, at or above this percent of the window the verdict is `slow`.
pub const SLOW_USED_AT: f64 = 80.0;
/// A week this many points ahead of an even burn is `slow`.
pub const WEEK_AHEAD_BY: f64 = 10.0;
/// A reading older than this many minutes is called out in the reason.
pub const STALE_AFTER_MIN: i64 = 30;
/// The pace label's margin around an even burn, in percentage points.
const EVEN_MARGIN: f64 = 5.0;

/// The provider [`budget`] prefers when the readings hold several.
pub const PRIMARY_PROVIDER: &str = "claude";

/// `in * w.input + cw * w.cache_write + cr * w.cache_read + out * w.output`, in input-token units.
pub fn cost_eq(u: &TokenUsage, w: &CostWeights) -> f64 {
    u.input as f64 * w.input
        + u.cache_write as f64 * w.cache_write
        + u.cache_read as f64 * w.cache_read
        + u.output as f64 * w.output
}

/// Least squares of window percent on `cost_eq`, from `(cost_eq, window %)` points; reports `n` and `r2`.
/// Points that are not finite are dropped. The model is calibrated with [`MIN_POINTS`] or more points, `r2` of
/// [`MIN_R2`] or more and a positive slope; otherwise nothing is guessed.
pub fn calibrate(points: &[(f64, f64)]) -> Calibration {
    let pts: Vec<(f64, f64)> = points
        .iter()
        .copied()
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect();
    let mut c = Calibration::default();
    c.n = u32::try_from(pts.len()).unwrap_or(u32::MAX);
    if pts.len() < 2 {
        return c;
    }
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let syy: f64 = pts.iter().map(|p| (p.1 - my).powi(2)).sum();
    if sxx <= f64::EPSILON * n {
        c.intercept = my;
        return c;
    }
    c.slope = sxy / sxx;
    c.intercept = my - c.slope * mx;
    let ss_res: f64 = pts.iter().map(|p| (p.1 - (c.intercept + c.slope * p.0)).powi(2)).sum();
    c.r2 = if syy > 0.0 {
        (1.0 - ss_res / syy).clamp(0.0, 1.0)
    } else {
        0.0
    };
    c.calibrated = c.n >= MIN_POINTS && c.r2 >= MIN_R2 && c.slope > 0.0;
    c
}

/// The budget verdict from the current usage, the quota history and the calibration. It judges the primary
/// provider's reading when there is one, else the first reading with the configured window; `usage` is
/// returned in full.
pub fn budget(
    usage: &[Usage],
    history: &[QuotaPoint],
    cal: &Calibration,
    cfg: &BudgetCfg,
    now: DateTime<Utc>,
) -> Budget {
    let provider = usage
        .iter()
        .find(|u| u.provider == PRIMARY_PROVIDER && find_window(u, &cfg.window).is_some())
        .or_else(|| usage.iter().find(|u| find_window(u, &cfg.window).is_some()))
        .map_or(PRIMARY_PROVIDER, |u| u.provider.as_str());
    budget_for(provider, usage, history, cal, cfg, now)
}

/// [`budget`] for one named provider.
pub fn budget_for(
    provider: &str,
    usage: &[Usage],
    history: &[QuotaPoint],
    cal: &Calibration,
    cfg: &BudgetCfg,
    now: DateTime<Utc>,
) -> Budget {
    let mut b = Budget::default();
    b.calibration = cal.clone();
    b.usage = usage.to_vec();
    let label = if cfg.window.trim().is_empty() {
        "5h"
    } else {
        cfg.window.trim()
    };
    let Some(u) = usage.iter().find(|u| u.provider == provider) else {
        b.verdict = Verdict::Go;
        b.reason = format!("no {provider} quota reading; the budget is unknown");
        return b;
    };
    let Some(w) = find_window(u, label) else {
        b.verdict = Verdict::Go;
        b.reason = format!("the {provider} reading has no {label} window; the budget is unknown");
        return b;
    };
    if let Some(r) = w.resets
        && r <= now
    {
        b.verdict = Verdict::Go;
        b.reason = format!("the {label} window reset after the last reading");
        return b;
    }
    b.window_used_pct = Some(w.used);
    b.resets_in_min = w
        .resets
        .map(|r| u32::try_from(((r - now).num_seconds().max(0) + 59) / 60).unwrap_or(u32::MAX));

    let s = pace::series(history, provider, &w.label, now - Duration::hours(2));
    let burn = pace::burn(&s, now, Duration::hours(1));
    let proj = burn.and_then(|r| pace::project(w, r, now));
    let even = pace::elapsed(w, now).map(|e| e * 100.0);
    let mut p = Pace::default();
    p.window = w.label.clone();
    p.burn_per_hour = burn;
    p.projected_at_reset = proj.map(|x| x.at_reset);
    p.label = match even {
        Some(e) if w.used > e + EVEN_MARGIN => "ahead".into(),
        Some(e) if w.used < e - EVEN_MARGIN => "behind".into(),
        Some(_) => "on".into(),
        None => String::new(),
    };
    b.pace = Some(p);

    let resets = b
        .resets_in_min
        .map(|m| format!(", resets in {}", minutes(m)))
        .unwrap_or_default();
    let week = u.windows.iter().find(|x| x.label == "week");
    let (verdict, mut reason) = if w.used >= HOLD_AT {
        (Verdict::Hold, format!("{label} window at {:.0} %{resets}", w.used))
    } else if let (Some(x), Some(r)) = (proj, burn)
        && let Some(full) = x.full_in
    {
        (
            Verdict::Hold,
            format!(
                "{label} window projected full in {} at {r:.1} %/h{resets}",
                minutes(u32::try_from(full.num_minutes().max(0)).unwrap_or(u32::MAX))
            ),
        )
    } else if let Some(wk) = week.filter(|wk| wk.used >= HOLD_AT) {
        (Verdict::Hold, format!("week window at {:.0} %", wk.used))
    } else if let Some(x) = proj.filter(|x| x.at_reset >= SLOW_AT) {
        (
            Verdict::Slow,
            format!(
                "projected {:.0} % at reset ({:.1} %/h){resets}",
                x.at_reset,
                burn.unwrap_or(0.0)
            ),
        )
    } else if proj.is_none() && w.used >= SLOW_USED_AT {
        (
            Verdict::Slow,
            format!("{label} window at {:.0} % with no pace yet{resets}", w.used),
        )
    } else if let Some((wk, gone)) = week.and_then(|wk| pace::elapsed(wk, now).map(|e| (wk, e * 100.0)))
        && wk.used > gone + WEEK_AHEAD_BY
    {
        (
            Verdict::Slow,
            format!("week window at {:.0} % with {gone:.0} % of the week gone", wk.used),
        )
    } else if let Some(msg) = week.and_then(|wk| week_short(wk, w, cfg)) {
        (Verdict::Slow, msg)
    } else {
        let head = match proj {
            Some(x) => format!("projected {:.0} % at reset", x.at_reset),
            None => format!("{label} window at {:.0} %", w.used),
        };
        (Verdict::Go, format!("{head}{resets}"))
    };
    if cal.calibrated && cal.slope > 0.0 {
        let used = proj.map_or(w.used, |x| x.at_reset.max(w.used));
        let left = ((100.0 - used) / cal.slope).max(0.0);
        reason.push_str(&format!("; about {} cost_eq left in the window", compact(left)));
    }
    let age = (now - u.read_at).num_minutes();
    if u.stale || age > STALE_AFTER_MIN {
        reason.push_str(&format!(
            "; reading {} old",
            minutes(u32::try_from(age.max(0)).unwrap_or(u32::MAX))
        ));
    }
    b.verdict = verdict;
    b.reason = reason;
    b
}

/// With a measured share of the week per window: `slow` when the week has less left than the rest of this
/// window could take.
fn week_short(week: &Window, five: &Window, cfg: &BudgetCfg) -> Option<String> {
    if cfg.window_share_of_week <= 0.0 {
        return None;
    }
    let rest_of_window = cfg.window_share_of_week * 100.0 * (100.0 - five.used).max(0.0) / 100.0;
    let left = (100.0 - week.used).max(0.0);
    (left < rest_of_window).then(|| {
        format!("the week has {left:.0} % left, less than the {rest_of_window:.0} % the rest of this window could take")
    })
}

fn find_window<'a>(u: &'a Usage, label: &str) -> Option<&'a Window> {
    u.windows.iter().find(|w| w.label == label)
}

/// `47 min`, `2 h 05 min`.
fn minutes(m: u32) -> String {
    if m < 60 {
        format!("{m} min")
    } else {
        format!("{} h {:02} min", m / 60, m % 60)
    }
}

/// `950`, `12k`, `3.4M`.
fn compact(x: f64) -> String {
    if x >= 1e6 {
        format!("{:.1}M", x / 1e6)
    } else if x >= 1e4 {
        format!("{:.0}k", x / 1e3)
    } else {
        format!("{x:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(min: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap() + Duration::minutes(min)
    }

    fn window(label: &str, used: f64, resets: DateTime<Utc>) -> Window {
        let mut w = Window::default();
        w.label = label.into();
        w.used = used;
        w.resets = Some(resets);
        w
    }

    fn usage(provider: &str, windows: Vec<Window>, read_at: DateTime<Utc>) -> Usage {
        let mut u = Usage::default();
        u.provider = provider.into();
        u.windows = windows;
        u.read_at = read_at;
        u
    }

    /// Readings every 15 minutes over the last hour, rising by `per_hour`, ending at `used` at `now`.
    fn history(provider: &str, now: DateTime<Utc>, used: f64, per_hour: f64) -> Vec<QuotaPoint> {
        (0..=4)
            .map(|i| {
                let mut p = QuotaPoint::default();
                p.source = provider.into();
                p.at = now - Duration::minutes(60 - 15 * i);
                p.windows = vec![("5h".into(), used - per_hour * (60.0 - 15.0 * i as f64) / 60.0)];
                p
            })
            .collect()
    }

    #[test]
    fn cost_eq_weights_each_token_kind() {
        let u = TokenUsage::new(1000, 200, 10_000, 300);
        let w = CostWeights::default();
        assert!((cost_eq(&u, &w) - (1000.0 + 250.0 + 1000.0 + 1500.0)).abs() < 1e-9);
        let mut heavy = CostWeights::default();
        heavy.output = 10.0;
        assert!((cost_eq(&u, &heavy) - 5250.0).abs() < 1e-9);
        assert_eq!(cost_eq(&TokenUsage::default(), &w), 0.0);
    }

    #[test]
    fn calibration_needs_points_and_fit() {
        let line: Vec<(f64, f64)> = (1..=6).map(|i| (i as f64 * 1e5, i as f64 * 2.0 + 1.0)).collect();
        let c = calibrate(&line);
        assert_eq!(c.n, 6);
        assert!(c.calibrated);
        assert!((c.slope - 2e-5).abs() < 1e-12 && (c.intercept - 1.0).abs() < 1e-6 && c.r2 > 0.999);
        let few = calibrate(&line[..4]);
        assert!(!few.calibrated, "under five points");
        assert!(few.r2 > 0.999);
        let noise = [(1.0, 5.0), (2.0, 1.0), (3.0, 6.0), (4.0, 0.5), (5.0, 4.0), (6.0, 1.0)];
        let c = calibrate(&noise);
        assert!(!c.calibrated && c.r2 < MIN_R2);
        let flat = calibrate(&[(3.0, 1.0), (3.0, 2.0), (3.0, 4.0), (3.0, 5.0), (3.0, 1.0)]);
        assert!(!flat.calibrated && flat.slope == 0.0);
        let down: Vec<(f64, f64)> = (1..=6).map(|i| (i as f64, 20.0 - i as f64)).collect();
        assert!(!calibrate(&down).calibrated, "a negative slope is not a cost model");
        assert_eq!(calibrate(&[(f64::NAN, 1.0)]).n, 0);
    }

    #[test]
    fn budget_go_slow_hold() {
        let now = t(0);
        let cal = Calibration::default();
        let cfg = BudgetCfg::default();
        let resets = now + Duration::hours(2);
        // 30 % at 5 %/h with 2 h left: about 40 % at reset.
        let u = vec![usage("claude", vec![window("5h", 30.0, resets)], now)];
        let b = budget(&u, &history("claude", now, 30.0, 5.0), &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Go, "{}", b.reason);
        assert_eq!(b.reason, "projected 40 % at reset, resets in 2 h 00 min");
        assert_eq!(b.window_used_pct, Some(30.0));
        assert_eq!(b.resets_in_min, Some(120));
        let p = b.pace.unwrap();
        assert_eq!(p.burn_per_hour, Some(5.0));
        assert_eq!(p.label, "behind", "30 % used with 60 % of the window gone");
        // 50 % at 20 %/h with 2 h left: 90 % at reset.
        let b = budget(
            &u_at(50.0, resets, now),
            &history("claude", now, 50.0, 20.0),
            &cal,
            &cfg,
            now,
        );
        assert_eq!(b.verdict, Verdict::Slow, "{}", b.reason);
        assert!(
            b.reason.starts_with("projected 90 % at reset (20.0 %/h)"),
            "{}",
            b.reason
        );
        // 70 % at 30 %/h: full in one hour, before the reset.
        let b = budget(
            &u_at(70.0, resets, now),
            &history("claude", now, 70.0, 30.0),
            &cal,
            &cfg,
            now,
        );
        assert_eq!(b.verdict, Verdict::Hold, "{}", b.reason);
        assert!(
            b.reason.starts_with("5h window projected full in 1 h 00 min"),
            "{}",
            b.reason
        );
        // Nearly full.
        let b = budget(&u_at(96.0, resets, now), &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Hold);
        assert_eq!(b.reason, "5h window at 96 %, resets in 2 h 00 min");
        // High with no pace yet.
        assert_eq!(
            budget(&u_at(82.0, resets, now), &[], &cal, &cfg, now).verdict,
            Verdict::Slow
        );
    }

    fn u_at(used: f64, resets: DateTime<Utc>, now: DateTime<Utc>) -> Vec<Usage> {
        vec![usage("claude", vec![window("5h", used, resets)], now)]
    }

    #[test]
    fn budget_weekly_window_and_share() {
        let now = t(0);
        let cal = Calibration::default();
        let mut cfg = BudgetCfg::default();
        let five = window("5h", 20.0, now + Duration::hours(3));
        // Half the week gone and 70 % used: ahead of an even burn.
        let week = window("week", 70.0, now + Duration::hours(84));
        let b = budget(&[usage("claude", vec![five.clone(), week], now)], &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Slow, "{}", b.reason);
        assert_eq!(b.reason, "week window at 70 % with 50 % of the week gone");
        let full_week = window("week", 97.0, now + Duration::hours(10));
        let b = budget(
            &[usage("claude", vec![five.clone(), full_week], now)],
            &[],
            &cal,
            &cfg,
            now,
        );
        assert_eq!(b.verdict, Verdict::Hold);
        // A measured share: a window costs 17 % of the week, 80 % of this one is left (13.6 %), the week has 10 %.
        cfg.window_share_of_week = 0.17;
        let week = window("week", 90.0, now + Duration::hours(1));
        let b = budget(&[usage("claude", vec![five, week], now)], &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Slow, "{}", b.reason);
        assert!(b.reason.starts_with("the week has 10 % left"), "{}", b.reason);
    }

    #[test]
    fn budget_without_readings_and_with_old_ones() {
        let now = t(0);
        let cal = Calibration::default();
        let cfg = BudgetCfg::default();
        let b = budget(&[], &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Go);
        assert_eq!(b.reason, "no claude quota reading; the budget is unknown");
        let reset = vec![usage(
            "claude",
            vec![window("5h", 99.0, now - Duration::minutes(5))],
            now,
        )];
        let b = budget(&reset, &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Go, "the window reset since");
        let mut old = usage(
            "claude",
            vec![window("5h", 10.0, now + Duration::hours(4))],
            now - Duration::minutes(45),
        );
        old.stale = true;
        let b = budget(&[old], &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Go);
        assert!(b.reason.ends_with("; reading 45 min old"), "{}", b.reason);
        // Another provider only: it is judged, and every reading is returned.
        let other = vec![usage("exec1", vec![window("5h", 96.0, now + Duration::hours(1))], now)];
        let b = budget(&other, &[], &cal, &cfg, now);
        assert_eq!(b.verdict, Verdict::Hold);
        assert_eq!(b.usage.len(), 1);
    }

    #[test]
    fn calibrated_budget_states_the_headroom() {
        let now = t(0);
        let line: Vec<(f64, f64)> = (1..=6).map(|i| (i as f64 * 1e5, i as f64 * 2.0)).collect();
        let cal = calibrate(&line);
        assert!(cal.calibrated);
        let u = vec![usage("claude", vec![window("5h", 40.0, now + Duration::hours(4))], now)];
        let b = budget(&u, &[], &cal, &BudgetCfg::default(), now);
        // 60 points left at 2e-5 points per cost_eq unit.
        assert!(
            b.reason.ends_with("; about 3.0M cost_eq left in the window"),
            "{}",
            b.reason
        );
        assert!(b.calibration.calibrated);
    }
}
