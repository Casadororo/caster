//! The quota cache and history, `<data_local_dir>/caster/quota/{cache,history}.jsonl`: numbers only.
//!
//! Ported from the cockpit's quota cache. A line holds a provider name, a time and the windows (label, percent
//! used, reset time): never a token, a header or a note. `cache.jsonl` keeps the last good reading per
//! provider; `history.jsonl` keeps every reading, and readers look at its last 4 MiB.

use crate::fsx::{atomic_write, tail};
use crate::opsfs;
use crate::text::{one_line, parse_time};
use caster_contracts::CasterError;
use caster_contracts::economy::{QuotaPoint, Usage, Window};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CACHE: &str = "cache.jsonl";
const HISTORY: &str = "history.jsonl";
/// How much of the history a read looks at.
const HISTORY_TAIL: u64 = 4 * 1024 * 1024;

/// The last good reading per provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaCache {
    dir: PathBuf,
}

impl QuotaCache {
    /// The cache in `dir` (`<data_local_dir>/caster/quota`). Nothing is created until a store.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The last reading stored for `name`, not stale and without a note; `None` when there is none.
    pub fn load(&self, name: &str) -> Option<Usage> {
        let text = std::fs::read_to_string(self.dir.join(CACHE)).ok()?;
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["source"].as_str() == Some(name))
            .filter_map(|v| usage_of(name, &v))
            .next_back()
    }

    /// Stores the reading and appends it to the history.
    ///
    /// Best effort: a cache that cannot be written (another process holds its lock for 2 s, a full disk) loses
    /// this reading and nothing else.
    pub fn store(&self, name: &str, u: &Usage) {
        let Ok(_lock) = opsfs::lock_within(&self.dir, Duration::from_secs(2)) else {
            return;
        };
        let line = line_of(name, u);
        let cache = self.dir.join(CACHE);
        let mut lines: Vec<String> = std::fs::read_to_string(&cache)
            .unwrap_or_default()
            .lines()
            .filter(|l| {
                serde_json::from_str::<Value>(l)
                    .ok()
                    .is_some_and(|v| v["source"].as_str().is_some_and(|s| s != name))
            })
            .map(str::to_string)
            .collect();
        lines.push(line.clone());
        let _ = atomic_write(&cache, (lines.join("\n") + "\n").as_bytes());
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(HISTORY))
        {
            let _ = f.write(format!("{line}\n").as_bytes());
        }
    }
}

/// The numbers-only line of a reading.
fn line_of(name: &str, u: &Usage) -> String {
    let windows: Vec<Value> = u
        .windows
        .iter()
        .map(|w| json!({"label": w.label, "used": w.used, "resets": w.resets.map(|t| t.to_rfc3339())}))
        .collect();
    json!({"source": name, "read_at": u.read_at.to_rfc3339(), "windows": windows}).to_string()
}

fn usage_of(name: &str, v: &Value) -> Option<Usage> {
    let mut u = Usage::default();
    u.provider = name.to_string();
    u.read_at = v["read_at"].as_str().and_then(parse_time)?;
    u.windows = v["windows"]
        .as_array()?
        .iter()
        .map(|w| {
            let mut win = Window::default();
            win.label = w["label"].as_str().unwrap_or("").into();
            win.used = w["used"].as_f64().unwrap_or(0.0);
            win.resets = w["resets"].as_str().and_then(parse_time);
            win
        })
        .collect();
    Some(u)
}

/// History points from `since` on.
pub fn history(dir: &Path, since: DateTime<Utc>) -> Vec<QuotaPoint> {
    let text = tail(&dir.join(HISTORY), HISTORY_TAIL).unwrap_or_default();
    parse_history(&text, since)
}

/// The readings in history text from `since` on, oldest first; lines that do not parse are skipped.
pub fn parse_history(text: &str, since: DateTime<Utc>) -> Vec<QuotaPoint> {
    let mut out: Vec<QuotaPoint> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let mut p = QuotaPoint::default();
            p.at = v["read_at"].as_str().and_then(parse_time)?;
            p.windows = v["windows"]
                .as_array()?
                .iter()
                .filter_map(|w| Some((w["label"].as_str()?.to_string(), w["used"].as_f64()?)))
                .collect();
            p.source = v["source"].as_str()?.to_string();
            Some(p)
        })
        .filter(|p| p.at >= since)
        .collect();
    out.sort_by_key(|p| p.at);
    out
}

/// A fresh reading (stored), or the cached one marked stale with the failure's fixed note.
///
/// The note is the error's message, which provider readers keep to fixed strings (`http 429`, `request failed:
/// timeout`, architecture §6.2). With nothing cached, the result has no windows, the note, and the epoch as its
/// time.
pub fn read_or_cached(fresh: Result<Usage, CasterError>, c: &QuotaCache, name: &str) -> Option<Usage> {
    match fresh {
        Ok(mut u) => {
            if u.provider.is_empty() {
                u.provider = name.to_string();
            }
            c.store(name, &u);
            Some(u)
        }
        Err(e) => {
            let note = one_line(&e.message, 80);
            match c.load(name) {
                Some(mut u) => {
                    u.stale = true;
                    u.note = Some(note);
                    Some(u)
                }
                None => {
                    let mut u = Usage::default();
                    u.provider = name.to_string();
                    u.note = Some(note);
                    Some(u)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::ErrorCode;

    fn usage(used: f64) -> Usage {
        let mut w = Window::default();
        w.label = "5h".into();
        w.used = used;
        let mut u = Usage::default();
        u.windows = vec![w];
        u.read_at = Utc::now();
        u
    }

    #[test]
    fn history_lines_parse_and_filter() {
        let text = r#"{"read_at":"2026-11-01T17:16:08Z","source":"claude","windows":[{"label":"5h","resets":null,"used":4.0},{"label":"week","used":19.0}]}
not json
{"read_at":"2026-11-01T17:14:31Z","source":"kimi","windows":[{"label":"5h","used":1.5}]}
{"read_at":"2026-10-20T00:00:00Z","source":"claude","windows":[]}"#;
        let h = parse_history(text, parse_time("2026-10-30T00:00:00Z").unwrap());
        assert_eq!(h.len(), 2, "the old line and the bad line drop");
        assert_eq!(h[0].source, "kimi", "oldest first");
        assert_eq!(h[1].windows, vec![("5h".to_string(), 4.0), ("week".to_string(), 19.0)]);
    }

    #[test]
    fn cache_round_trips_and_marks_stale() {
        let dir = tempfile::tempdir().unwrap();
        let cache = QuotaCache::new(dir.path().join("quota"));
        let got = read_or_cached(Ok(usage(12.5)), &cache, "t").unwrap();
        assert!(got.note.is_none());
        assert!(!got.stale);
        let stale = read_or_cached(
            Err(CasterError::new(ErrorCode::ProviderUnavailable, "http 429")),
            &cache,
            "t",
        )
        .unwrap();
        assert_eq!(stale.note.as_deref(), Some("http 429"));
        assert!(stale.stale);
        assert!((stale.windows[0].used - 12.5).abs() < 1e-9);
    }

    #[test]
    fn io_quota_cache_keeps_one_line_per_provider_and_full_history() {
        let dir = tempfile::tempdir().unwrap();
        let q = dir.path().join("quota");
        let cache = QuotaCache::new(q.clone());
        cache.store("claude", &usage(10.0));
        cache.store("kimi", &usage(3.0));
        cache.store("claude", &usage(20.0));
        let lines = std::fs::read_to_string(q.join(CACHE)).unwrap();
        assert_eq!(lines.lines().count(), 2);
        assert!((cache.load("claude").unwrap().windows[0].used - 20.0).abs() < 1e-9);
        assert_eq!(cache.load("kimi").unwrap().provider, "kimi");
        assert!(cache.load("other").is_none());
        let h = history(&q, DateTime::<Utc>::MIN_UTC);
        assert_eq!(h.len(), 3);
        let missing = read_or_cached(
            Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                "request failed: timeout",
            )),
            &cache,
            "other",
        )
        .unwrap();
        assert!(missing.windows.is_empty() && !missing.stale);
        assert_eq!(missing.note.as_deref(), Some("request failed: timeout"));
    }

    #[test]
    fn io_quota_cache_stores_numbers_only() {
        let dir = tempfile::tempdir().unwrap();
        let q = dir.path().join("quota");
        let cache = QuotaCache::new(q.clone());
        let mut u = usage(1.0);
        u.note = Some("canary-note-value".into());
        u.provider = "canary-provider-value".into();
        cache.store("claude", &u);
        for f in [CACHE, HISTORY] {
            let text = std::fs::read_to_string(q.join(f)).unwrap();
            assert!(!text.contains("canary"), "{f}: {text}");
        }
    }
}
