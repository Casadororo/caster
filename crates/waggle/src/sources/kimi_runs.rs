//! Kimi lanes from the clone: `build/kimi/<slice>.jsonl` (the live stream) and `<slice>.summary.json` (written at
//! the end by run_lane.py). A stream newer than its summary that moved in the last minutes is a run in progress.

use super::{mtime, one_line};
use crate::model::KimiRun;
use chrono::{Duration, Utc};
use serde_json::Value;
use std::path::Path;

pub fn read(clone: &Path, recent_days: i64) -> Vec<KimiRun> {
    let dir = clone.join("build").join("kimi");
    let cutoff = Utc::now() - Duration::days(recent_days);
    let mut runs = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return runs;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let Some(slice) = name.strip_suffix(".jsonl") else {
            continue;
        };
        if slice == "smoke" {
            continue;
        }
        let stream_m = mtime(&p);
        let summary = dir.join(format!("{slice}.summary.json"));
        let summary_m = mtime(&summary);
        let running =
            stream_m.is_some_and(|s| summary_m.is_none_or(|m| s > m) && Utc::now() - s < Duration::minutes(10));
        let newest = stream_m.max(summary_m);
        if !running && newest.is_some_and(|t| t < cutoff) {
            continue;
        }
        let v: Value = std::fs::read_to_string(&summary)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        runs.push(parse_summary(
            slice,
            &v,
            running,
            if running { None } else { summary_m },
        ));
    }
    runs.sort_by(|a, b| b.running.cmp(&a.running).then(b.finished.cmp(&a.finished)));
    runs
}

pub fn parse_summary(slice: &str, v: &Value, running: bool, finished: Option<chrono::DateTime<Utc>>) -> KimiRun {
    let last = v["last_message"].as_str().unwrap_or("");
    let accepted = last.lines().find_map(|l| {
        let l = l.to_lowercase();
        let i = l.find("accepted")?;
        let word: String = l[i + "accepted".len()..]
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .chars()
            .take_while(|c| c.is_alphanumeric())
            .collect();
        (!word.is_empty()).then_some(word)
    });
    KimiRun {
        slice: slice.to_string(),
        running,
        exit_code: if running { None } else { v["exit_code"].as_i64() },
        wall_s: v["wall_s"].as_f64(),
        finished,
        accepted,
        last: one_line(
            last.lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
                .take(6)
                .collect::<Vec<_>>()
                .join(" ")
                .as_str(),
            400,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_gives_accepted_and_text() {
        let v: Value = serde_json::from_str(
            r##"{"slice":"G28-E3C","exit_code":0,"wall_s":2431.0,
                "last_message":"# G28-E3C hand-off\n\n- branch: `kimi/G28-E3C`\n- sha: `a23db0e`\n- accepted: true\n"}"##,
        )
        .unwrap();
        let r = parse_summary("G28-E3C", &v, false, None);
        assert_eq!(r.exit_code, Some(0));
        assert_eq!(r.accepted.as_deref(), Some("true"));
        assert!(r.last.contains("a23db0e"));
        assert!(!r.last.contains("hand-off"));
        let v: Value = serde_json::from_str(r#"{"last_message":"accepted: **false** - t1 missed"}"#).unwrap();
        assert_eq!(parse_summary("x", &v, false, None).accepted.as_deref(), Some("false"));
    }
}
