//! Quota readings through the cache, the budget verdict and the cost calibration (architecture §13).

use crate::paths::quota_dir;
use caster_contracts::economy::{Budget, BudgetCfg, Calibration, CostWeights, QuotaPoint, TokenUsage, Usage};
use caster_contracts::ledger::{Event, LedgerLine};
use caster_core::economy::{budget, calibrate, cost_eq};
use caster_io::quota_cache::{self, QuotaCache};
use caster_op::Ctx;
use chrono::{DateTime, Duration, Utc};

/// The provider the budget judges first.
pub(crate) const PRIMARY: &str = "claude";
/// How far back the quota history is read for the pace.
const HISTORY_DAYS: i64 = 8;
/// The longest gap between two quota readings that still counts as one calibration interval.
const MAX_INTERVAL_MIN: i64 = 90;

/// How the quota readings are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuotaMode {
    /// A fresh read when the cached reading is older than `[quota] refresh_secs`, else the cache.
    Live,
    /// The cache only (the collector reads quotas on its own thread).
    CacheOnly,
}

/// The current reading of every configured quota source.
pub(crate) fn usages(ctx: &Ctx, mode: QuotaMode) -> Vec<Usage> {
    let cache = QuotaCache::new(quota_dir(&ctx.user));
    let refresh = Duration::seconds(i64::try_from(ctx.user.quota.refresh_secs).unwrap_or(i64::MAX).max(1));
    let may_read = ctx.caps.network && ctx.caps.read_claude_data;
    let now = ctx.now();
    ctx.providers
        .quotas
        .iter()
        .filter_map(|q| {
            let name = q.name().to_string();
            let cached = cache.load(&name);
            let fresh_enough = cached.as_ref().is_some_and(|u| now - u.read_at < refresh);
            if mode == QuotaMode::CacheOnly || fresh_enough || !may_read {
                return cached;
            }
            quota_cache::read_or_cached(q.read(), &cache, &name)
        })
        .collect()
}

/// Reads every quota source now and stores the readings (the collector's quota thread).
pub(crate) fn refresh_quotas(ctx: &Ctx) -> Vec<Usage> {
    let cache = QuotaCache::new(quota_dir(&ctx.user));
    if !(ctx.caps.network && ctx.caps.read_claude_data) {
        return usages(ctx, QuotaMode::CacheOnly);
    }
    ctx.providers
        .quotas
        .iter()
        .filter_map(|q| quota_cache::read_or_cached(q.read(), &cache, q.name()))
        .collect()
}

/// The quota history from `since` on, oldest first.
pub(crate) fn history(ctx: &Ctx, since: DateTime<Utc>) -> Vec<QuotaPoint> {
    quota_cache::history(&quota_dir(&ctx.user), since)
}

/// The budget settings of the primary provider.
pub(crate) fn budget_cfg(ctx: &Ctx) -> BudgetCfg {
    ctx.user.budget.get(PRIMARY).cloned().unwrap_or_default()
}

/// The budget verdict. Uncalibrated unless `calibrate_now` (`budget --calibrate`), which regresses the quota
/// deltas against the ledger's `cost_eq` over the same intervals.
pub(crate) fn budget_of(ctx: &Ctx, usage: &[Usage], ledger: &[LedgerLine], calibrate_now: bool) -> Budget {
    let now = ctx.now();
    let hist = history(ctx, now - Duration::days(HISTORY_DAYS));
    let cfg = budget_cfg(ctx);
    let cal = if calibrate_now {
        calibration(ctx, &hist, ledger, &cfg)
    } else {
        Calibration::default()
    };
    budget(usage, &hist, &cal, &cfg, now)
}

/// The cost weights of a model: the first `[cost_weights.<family>]` whose family the model name contains, else
/// `default`, else the list-price defaults.
pub(crate) fn weights_for(ctx: &Ctx, model: Option<&str>) -> CostWeights {
    let m = model.unwrap_or("").to_ascii_lowercase();
    ctx.user
        .cost_weights
        .iter()
        .find(|(family, _)| *family != "default" && !m.is_empty() && m.contains(&family.to_ascii_lowercase()))
        .map(|(_, w)| w.clone())
        .or_else(|| ctx.user.cost_weights.get("default").cloned())
        .unwrap_or_default()
}

/// The `cost_eq` of a ledger cost line: its own when set, else computed from its usage.
fn line_cost(ctx: &Ctx, usage: &TokenUsage, model: Option<&str>, recorded: f64) -> f64 {
    if recorded > 0.0 {
        recorded
    } else {
        cost_eq(usage, &weights_for(ctx, model))
    }
}

/// Least squares of the primary window's percent deltas on the `cost_eq` spent between consecutive readings.
/// An interval that crosses a reset (the percent drops) or is longer than [`MAX_INTERVAL_MIN`] is skipped.
pub(crate) fn calibration(ctx: &Ctx, hist: &[QuotaPoint], ledger: &[LedgerLine], cfg: &BudgetCfg) -> Calibration {
    let label = if cfg.window.trim().is_empty() {
        "5h"
    } else {
        cfg.window.trim()
    };
    let series: Vec<(DateTime<Utc>, f64)> = hist
        .iter()
        .filter(|p| p.source == PRIMARY)
        .filter_map(|p| p.windows.iter().find(|(l, _)| l == label).map(|(_, v)| (p.at, *v)))
        .collect();
    let costs: Vec<(DateTime<Utc>, f64)> = ledger
        .iter()
        .filter_map(|l| match &l.event {
            Event::Cost(c) => Some((l.ts, line_cost(ctx, &c.usage, c.model.as_deref(), c.cost_eq))),
            _ => None,
        })
        .collect();
    let mut points = Vec::new();
    for w in series.windows(2) {
        let ((t0, u0), (t1, u1)) = (w[0], w[1]);
        if u1 < u0 || (t1 - t0).num_minutes() > MAX_INTERVAL_MIN || t1 <= t0 {
            continue;
        }
        let spent: f64 = costs.iter().filter(|(t, _)| *t > t0 && *t <= t1).map(|(_, c)| c).sum();
        if spent > 0.0 || u1 > u0 {
            points.push((spent, u1 - u0));
        }
    }
    calibrate(&points)
}

/// A span such as `90m`, `24h` or `7d`.
pub(crate) fn parse_span(s: &str) -> Option<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = num.parse().ok()?;
    match unit.trim() {
        "m" | "min" => Some(Duration::minutes(n)),
        "h" => Some(Duration::hours(n)),
        "d" => Some(Duration::days(n)),
        "w" => Some(Duration::weeks(n)),
        _ => None,
    }
}

/// The percent used of a usage's window, rounded.
pub(crate) fn window_pct(u: &Usage, label: &str) -> Option<u32> {
    u.windows
        .iter()
        .find(|w| w.label == label)
        .map(|w| w.used.clamp(0.0, 1000.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::economy::Window;
    use caster_contracts::ledger::{CostEvent, Source};
    use caster_op::fakes::{self, FakeQuota};
    use std::sync::Arc;

    fn usage(provider: &str, used: f64, at: DateTime<Utc>) -> Usage {
        let mut w = Window::default();
        w.label = "5h".into();
        w.used = used;
        w.resets = Some(at + Duration::hours(3));
        let mut u = Usage::default();
        u.provider = provider.into();
        u.windows = vec![w];
        u.read_at = at;
        u
    }

    fn ctx_in(dir: &std::path::Path) -> Ctx {
        let mut ctx = fakes::ctx(dir);
        ctx.user.ops.root = dir.join("ops").to_string_lossy().into_owned();
        ctx.caps = caster_op::Capabilities::all();
        ctx
    }

    #[test]
    fn state_quota_reads_through_the_cache_by_refresh_age() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = ctx_in(dir.path());
        let now = ctx.now();
        let q = Arc::new(FakeQuota::new("claude", usage("claude", 40.0, now)));
        ctx.providers.quotas = vec![q.clone()];
        let first = usages(&ctx, QuotaMode::Live);
        assert_eq!(first.len(), 1);
        assert_eq!(q.reads(), 1);
        let second = usages(&ctx, QuotaMode::Live);
        assert_eq!(q.reads(), 1, "a reading younger than refresh_secs comes from the cache");
        assert!((second[0].windows[0].used - 40.0).abs() < 1e-9);
        ctx.caps.network = false;
        let _ = usages(&ctx, QuotaMode::Live);
        assert_eq!(q.reads(), 1, "no network, no read");
        assert!(quota_dir(&ctx.user).starts_with(dir.path().join("ops")));
    }

    #[test]
    fn state_calibration_pairs_quota_deltas_with_cost() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx_in(dir.path());
        let t0 = ctx.now();
        let mut hist = Vec::new();
        let mut ledger = Vec::new();
        for i in 0..8 {
            let at = t0 + Duration::minutes(30 * i);
            let mut p = QuotaPoint::default();
            p.source = "claude".into();
            p.at = at;
            p.windows = vec![("5h".into(), 2.0 * i as f64)];
            hist.push(p);
            if i > 0 {
                let mut c = CostEvent::default();
                c.cost_eq = 1000.0 + 10.0 * i as f64;
                ledger.push(LedgerLine::new(
                    at - Duration::minutes(1),
                    Source::default(),
                    Event::Cost(c),
                ));
            }
        }
        let cal = calibration(&ctx, &hist, &ledger, &BudgetCfg::default());
        assert_eq!(cal.n, 7);
        assert!(cal.slope >= 0.0);
        let none = calibration(&ctx, &hist[..3], &ledger, &BudgetCfg::default());
        assert!(!none.calibrated, "two points are not enough");
    }

    #[test]
    fn state_spans_parse() {
        assert_eq!(parse_span("24h"), Some(Duration::hours(24)));
        assert_eq!(parse_span("7d"), Some(Duration::days(7)));
        assert_eq!(parse_span("90m"), Some(Duration::minutes(90)));
        assert_eq!(parse_span("soon"), None);
    }

    #[test]
    fn state_weights_pick_the_model_family() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = ctx_in(dir.path());
        let mut w = CostWeights::default();
        w.output = 9.0;
        ctx.user.cost_weights.insert("opus".into(), w);
        assert!((weights_for(&ctx, Some("claude-opus-x")).output - 9.0).abs() < 1e-9);
        assert!((weights_for(&ctx, Some("other")).output - 5.0).abs() < 1e-9);
    }
}
