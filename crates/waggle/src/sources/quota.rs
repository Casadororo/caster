//! Claude and Kimi quotas. Tokens are read from each CLI's own credentials file, sent only to that vendor's
//! endpoint, and never logged, displayed or written anywhere. The last good reading is cached in waggle's data dir
//! (numbers only) so a restart or an expired token still shows the last known state.

use super::parse_time;
use crate::model::{QuotaPoint, Usage, Window};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Claude's 5 h and 7 day windows for the account logged in under `claude_home`.
pub fn claude(claude_home: &Path) -> Result<Usage, String> {
    let cred: Value = read_json(&claude_home.join(".credentials.json")).ok_or("no credentials")?;
    let oauth = &cred["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().ok_or("no access token")?;
    if let Some(exp) = oauth["expiresAt"].as_i64()
        && exp <= Utc::now().timestamp_millis()
    {
        return Err("token expired (Claude Code refreshes it)".into());
    }
    let mut resp = agent()
        .get(CLAUDE_USAGE_URL)
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", "waggle")
        .call()
        .map_err(|e| format!("request failed: {}", kind(&e)))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("http {status}"));
    }
    let body: Value = resp.body_mut().read_json().map_err(|_| "bad json".to_string())?;
    Ok(parse_claude(&body))
}

pub fn parse_claude(body: &Value) -> Usage {
    let mut windows = Vec::new();
    for (key, label) in [
        ("five_hour", "5h"),
        ("seven_day", "week"),
        ("seven_day_opus", "week opus"),
    ] {
        let w = &body[key];
        if let Some(used) = w["utilization"].as_f64() {
            windows.push(Window {
                label: label.into(),
                used,
                resets: w["resets_at"].as_str().and_then(parse_time),
            });
        }
    }
    Usage {
        windows,
        read_at: Utc::now(),
        note: None,
    }
}

/// Kimi Code's 5 h and month windows, with the token the Kimi CLI keeps (it refreshes it only while it runs).
pub fn kimi(kimi_home: &Path) -> Result<Usage, String> {
    let folder = kimi_home.join("credentials");
    let file = std::fs::read_dir(&folder)
        .map_err(|_| "no credentials".to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .ok_or("no credentials")?;
    let cred: Value = read_json(&file).ok_or("bad credentials")?;
    let token = cred["access_token"].as_str().ok_or("no access token")?;
    if cred["expires_at"].as_f64().unwrap_or(0.0) <= (Utc::now().timestamp() + 10) as f64 {
        return Err("token expired (refreshes when Kimi runs)".into());
    }
    let base = kimi_base_url(&kimi_home.join("config.toml"));
    let device = std::fs::read_to_string(kimi_home.join("device_id")).unwrap_or_default();
    let ascii = |s: String| s.chars().filter(char::is_ascii).collect::<String>();
    let host = ascii(std::env::var("COMPUTERNAME").unwrap_or_default());
    let version = "2.3.3";
    let mut resp = agent()
        .get(&format!("{base}/usages"))
        .header("Authorization", &format!("Bearer {token}"))
        .header("User-Agent", &format!("kimi-code-cli/{version}"))
        .header("X-Msh-Platform", "kimi_code_cli")
        .header("X-Msh-Version", version)
        .header("X-Msh-Device-Name", &host)
        .header("X-Msh-Device-Model", "Windows AMD64")
        .header("X-Msh-Os-Version", "10")
        .header("X-Msh-Device-Id", device.trim())
        .call()
        .map_err(|e| format!("request failed: {}", kind(&e)))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("http {status}"));
    }
    let body: Value = resp.body_mut().read_json().map_err(|_| "bad json".to_string())?;
    Ok(parse_kimi(&body))
}

fn kimi_base_url(config: &Path) -> String {
    let default = "https://api.kimi.ai/coding/v1".to_string();
    let Ok(text) = std::fs::read_to_string(config) else {
        return default;
    };
    text.lines()
        .map(str::trim)
        .find(|l| l.starts_with("base_url") && l.ends_with("/coding/v1\""))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .unwrap_or(default)
}

pub fn parse_kimi(body: &Value) -> Usage {
    let u = &body["usages"];
    let mut windows = Vec::new();
    for (key, label) in [("limit_5h", "5h"), ("limit_month_total", "month")] {
        if let Some(r) = u[key]["used_ratio"].as_f64() {
            windows.push(Window {
                label: label.into(),
                used: r * 100.0,
                resets: u[key]["reset_time"].as_str().and_then(parse_time),
            });
        }
    }
    Usage {
        windows,
        read_at: Utc::now(),
        note: None,
    }
}

fn kind(e: &ureq::Error) -> &'static str {
    match e {
        ureq::Error::Timeout(_) => "timeout",
        ureq::Error::Io(_) => "network",
        _ => "error",
    }
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// The numbers-only cache: `<data>/quota-<name>.json`.
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn load(&self, name: &str) -> Option<Usage> {
        let v = read_json(&self.dir.join(format!("quota-{name}.json")))?;
        let read_at = v["read_at"].as_str().and_then(parse_time)?;
        let windows = v["windows"]
            .as_array()?
            .iter()
            .map(|w| Window {
                label: w["label"].as_str().unwrap_or("").into(),
                used: w["used"].as_f64().unwrap_or(0.0),
                resets: w["resets"].as_str().and_then(parse_time),
            })
            .collect();
        Some(Usage {
            windows,
            read_at,
            note: None,
        })
    }

    pub fn store(&self, name: &str, u: &Usage) {
        let windows: Vec<Value> = u
            .windows
            .iter()
            .map(|w| serde_json::json!({"label": w.label, "used": w.used, "resets": w.resets.map(|t| t.to_rfc3339())}))
            .collect();
        let v = serde_json::json!({"read_at": u.read_at.to_rfc3339(), "windows": windows});
        if std::fs::create_dir_all(&self.dir).is_ok() {
            let _ = std::fs::write(self.dir.join(format!("quota-{name}.json")), v.to_string());
            let line = format!(
                "{}\n",
                serde_json::json!({"source": name, "read_at": u.read_at.to_rfc3339(), "windows": windows})
            );
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("quota-history.jsonl"))
            {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

/// The readings since `since`, oldest first, from `<data>/quota-history.jsonl` (its last 4 MiB).
pub fn history(dir: &Path, since: DateTime<Utc>) -> Vec<QuotaPoint> {
    let text = super::tail(&dir.join("quota-history.jsonl"), 4 * 1024 * 1024).unwrap_or_default();
    parse_history(&text, since)
}

pub fn parse_history(text: &str, since: DateTime<Utc>) -> Vec<QuotaPoint> {
    let mut out: Vec<QuotaPoint> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let at = v["read_at"].as_str().and_then(parse_time)?;
            let windows = v["windows"]
                .as_array()?
                .iter()
                .filter_map(|w| Some((w["label"].as_str()?.to_string(), w["used"].as_f64()?)))
                .collect();
            Some(QuotaPoint {
                source: v["source"].as_str()?.to_string(),
                at,
                windows,
            })
        })
        .filter(|p| p.at >= since)
        .collect();
    out.sort_by_key(|p| p.at);
    out
}

/// A fresh reading, or the cached one marked with why it is stale.
pub fn read_or_cached(fresh: Result<Usage, String>, cache: &Cache, name: &str) -> Option<Usage> {
    match fresh {
        Ok(u) => {
            cache.store(name, &u);
            Some(u)
        }
        Err(why) => match cache.load(name) {
            Some(mut u) => {
                u.note = Some(why);
                Some(u)
            }
            None => Some(Usage {
                windows: vec![],
                read_at: DateTime::<Utc>::MIN_UTC,
                note: Some(why),
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_body_gives_two_windows() {
        let body: Value = serde_json::from_str(
            r#"{"five_hour":{"utilization":2.0,"resets_at":"2026-11-01T21:49:59.628484+00:00"},
                "seven_day":{"utilization":18.0,"resets_at":"2026-11-07T08:59:59+00:00"},"seven_day_opus":null}"#,
        )
        .unwrap();
        let u = parse_claude(&body);
        assert_eq!(u.windows.len(), 2);
        assert_eq!(u.windows[0].label, "5h");
        assert!((u.windows[1].used - 18.0).abs() < 1e-9);
        assert!(u.windows[0].resets.is_some());
    }

    #[test]
    fn kimi_body_gives_percentages() {
        let body: Value = serde_json::from_str(
            r#"{"usages":{"limit_5h":{"used_ratio":0.2351,"reset_time":"2026-10-31T17:01:46Z"},
                "limit_month_total":{"used_ratio":0.1907,"reset_time":"2026-11-27T00:00:00Z"}}}"#,
        )
        .unwrap();
        let u = parse_kimi(&body);
        assert_eq!(u.windows.len(), 2);
        assert!((u.windows[0].used - 23.51).abs() < 1e-6);
        assert_eq!(u.windows[1].label, "month");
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
        let dir = std::env::temp_dir().join(format!("waggle-cache-{}", std::process::id()));
        let cache = Cache::new(dir.clone());
        let u = Usage {
            windows: vec![Window {
                label: "5h".into(),
                used: 12.5,
                resets: None,
            }],
            read_at: Utc::now(),
            note: None,
        };
        let got = read_or_cached(Ok(u), &cache, "t").unwrap();
        assert!(got.note.is_none());
        let stale = read_or_cached(Err("http 429".into()), &cache, "t").unwrap();
        assert_eq!(stale.note.as_deref(), Some("http 429"));
        assert!((stale.windows[0].used - 12.5).abs() < 1e-9);
        std::fs::remove_dir_all(&dir).ok();
    }
}
