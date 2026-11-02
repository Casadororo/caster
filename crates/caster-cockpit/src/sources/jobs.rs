//! Claude Code background jobs (`<claude_home>/jobs/<short>/state.json`) and the live sessions that hold them
//! (`<claude_home>/sessions/<pid>.json`, checked against the process table because pids get reused).

use super::{millis, parse_time};
use crate::model::Job;
use chrono::{Duration, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

pub struct Live {
    pub busy: bool,
}

/// jobId -> live session, for sessions whose pid is a running process.
pub fn live_sessions(claude_home: &Path) -> HashMap<String, Live> {
    let mut out = HashMap::new();
    let Ok(dir) = std::fs::read_dir(claude_home.join("sessions")) else {
        return out;
    };
    let Ok(mut sys) = System::new() else { return out };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    for e in dir.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(pid) = v["pid"].as_u64() else { continue };
        if sys.process(Pid::from_u32(pid as u32)).is_none() {
            continue;
        }
        let key = v["jobId"].as_str().or(v["name"].as_str()).unwrap_or("").to_string();
        if !key.is_empty() {
            out.insert(
                key,
                Live {
                    busy: v["status"].as_str() == Some("busy"),
                },
            );
        }
    }
    out
}

pub fn read(claude_home: &Path, recent_days: i64) -> Vec<Job> {
    let live = live_sessions(claude_home);
    let cutoff = Utc::now() - Duration::days(recent_days);
    let mut jobs = Vec::new();
    let Ok(dir) = std::fs::read_dir(claude_home.join("jobs")) else {
        return jobs;
    };
    for e in dir.flatten() {
        let state = e.path().join("state.json");
        let Ok(text) = std::fs::read_to_string(&state) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let job = parse(&v, &e.file_name().to_string_lossy(), &live);
        if job.live || job.updated.is_some_and(|t| t >= cutoff) {
            jobs.push(job);
        }
    }
    jobs.sort_by(|a, b| b.live.cmp(&a.live).then(b.updated.cmp(&a.updated)));
    jobs
}

pub fn parse(v: &Value, folder: &str, live: &HashMap<String, Live>) -> Job {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let short = v["daemonShort"].as_str().unwrap_or(folder).to_string();
    let l = live.get(&short);
    Job {
        name: s("name"),
        state: s("state"),
        detail: super::one_line(&s("detail"), 300),
        needs: super::one_line(&s("needs"), 400),
        cwd: v["worktreePath"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(String::from)
            .unwrap_or_else(|| s("cwd")),
        session_id: s("sessionId"),
        updated: v["updatedAt"]
            .as_str()
            .and_then(parse_time)
            .or_else(|| v["updatedAt"].as_i64().and_then(millis)),
        tokens: v["tokens"].as_u64().unwrap_or(0),
        tasks: v["inFlight"]["tasks"].as_u64().unwrap_or(0),
        live: l.is_some(),
        busy: l.is_some_and(|l| l.busy),
        short,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_state_file() {
        let v: Value = serde_json::from_str(
            r#"{"state":"blocked","detail":"all merged\nand pushed","tempo":"idle","tokens":6958157,"name":"cinderhive",
                "sessionId":"4bac125b-7703","daemonShort":"4bac125b","cwd":"C:\\repo","worktreePath":"",
                "needs":"reply go to resume","inFlight":{"tasks":2,"queued":0},
                "updatedAt":"2026-11-01T16:53:18.134Z"}"#,
        )
        .unwrap();
        let mut live = HashMap::new();
        live.insert("4bac125b".to_string(), Live { busy: true });
        let j = parse(&v, "4bac125b", &live);
        assert_eq!(j.name, "cinderhive");
        assert_eq!(j.cwd, "C:\\repo");
        assert_eq!(j.detail, "all merged and pushed");
        assert!(j.live && j.busy);
        assert!(j.needs_input(), "blocked waits on the owner");
        assert_eq!(j.needs, "reply go to resume");
        assert_eq!(j.tasks, 2);
        assert_eq!(j.tokens, 6_958_157);
    }
}
