//! Agent sessions: `claude agents --json [--all]` (fact V7), with the job state files as the fallback and as a
//! source of detail (`<claude home>/jobs/<short>/state.json`), and the live sessions that hold them
//! (`<claude home>/sessions/<pid>.json`, checked against the process table because pids get reused). Ported from
//! the legacy terminal UI's `jobs.rs`.

use crate::ClaudeHome;
use crate::util::{millis, one_line, parse_time};
use caster_contracts::session::SessionInfo;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// How far back the fallback lists jobs that are not live, when finished ones are not asked for.
pub const RECENT_DAYS: i64 = 3;

/// One background job or session, with everything the legacy terminal UI shows of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Job {
    /// The short ID that `claude --bg` prints and `claude agents` lists.
    pub short: String,
    pub name: String,
    /// The provider's state word: `working`, `blocked`, `done` …
    pub state: String,
    pub detail: String,
    /// What the session says it needs from the owner (Claude Code fills it when the job is blocked).
    pub needs: String,
    pub cwd: String,
    pub session_id: String,
    pub started: Option<DateTime<Utc>>,
    pub updated: Option<DateTime<Utc>>,
    pub tokens: u64,
    /// Background tasks (agents, shells) the session has running.
    pub tasks: u64,
    /// A live process holds the session.
    pub live: bool,
    /// The live process reports busy (vs idle).
    pub busy: bool,
    /// Started with `claude --bg` (vs an interactive session).
    pub background: bool,
}

impl Job {
    /// Whether the job waits on the owner.
    pub fn needs_input(&self) -> bool {
        let s = self.state.to_lowercase();
        s.contains("need") || s.contains("input") || s.contains("blocked") || s.contains("approval")
    }

    /// The provider-neutral form.
    pub fn info(&self, home: Option<&ClaudeHome>) -> SessionInfo {
        let mut s = SessionInfo::default();
        s.session_id = self.session_id.clone();
        s.short_id = self.short.clone();
        s.name = self.name.clone();
        s.cwd = self.cwd.clone();
        s.state = self.state.clone();
        s.needs = self.needs.clone();
        s.background = self.background;
        s.live = self.live;
        s.started = self.started;
        s.updated = self.updated;
        s.transcript = home
            .and_then(|h| h.transcript(&self.session_id))
            .map(|p| crate::util::display_path(&p));
        s
    }

    /// Whether the state word says the job has ended.
    pub fn finished(&self) -> bool {
        matches!(
            self.state.to_lowercase().as_str(),
            "done" | "completed" | "finished" | "failed" | "stopped" | "killed" | "exited"
        )
    }
}

/// A live session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Live {
    pub busy: bool,
}

/// The pids among `pids` that are running processes.
pub fn running(pids: &[u32]) -> HashSet<u32> {
    if pids.is_empty() {
        return HashSet::new();
    }
    let Ok(mut sys) = System::new() else {
        return HashSet::new();
    };
    let list: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&list), true, ProcessRefreshKind::nothing());
    pids.iter()
        .copied()
        .filter(|p| sys.process(Pid::from_u32(*p)).is_some())
        .collect()
}

/// Job ID (or session name) to live session, for the session files whose pid is a running process.
pub fn live_sessions(claude_home: &Path) -> HashMap<String, Live> {
    let mut found = Vec::new();
    let Ok(dir) = std::fs::read_dir(claude_home.join("sessions")) else {
        return HashMap::new();
    };
    for e in dir.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(v) = read_json(&p) else { continue };
        let Some(pid) = v["pid"].as_u64().and_then(|p| u32::try_from(p).ok()) else {
            continue;
        };
        let key = v["jobId"].as_str().or(v["name"].as_str()).unwrap_or("").to_string();
        if !key.is_empty() {
            found.push((pid, key, v["status"].as_str() == Some("busy")));
        }
    }
    let pids: Vec<u32> = found.iter().map(|(p, _, _)| *p).collect();
    let alive = running(&pids);
    found
        .into_iter()
        .filter(|(p, _, _)| alive.contains(p))
        .map(|(_, key, busy)| (key, Live { busy }))
        .collect()
}

/// The jobs of the state files: every live one, and the others updated within `recent_days`.
pub fn read_jobs(claude_home: &Path, recent_days: i64) -> Vec<Job> {
    let live = live_sessions(claude_home);
    let cutoff = Utc::now() - Duration::days(recent_days.clamp(0, 36_500));
    let mut jobs = Vec::new();
    let Ok(dir) = std::fs::read_dir(claude_home.join("jobs")) else {
        return jobs;
    };
    for e in dir.flatten() {
        let Some(v) = read_json(&e.path().join("state.json")) else {
            continue;
        };
        let job = parse(&v, &e.file_name().to_string_lossy(), &live);
        if job.live || job.updated.is_some_and(|t| t >= cutoff) {
            jobs.push(job);
        }
    }
    sort(&mut jobs);
    jobs
}

/// One job state file.
pub fn parse(v: &Value, folder: &str, live: &HashMap<String, Live>) -> Job {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let short = v["daemonShort"].as_str().unwrap_or(folder).to_string();
    let l = live.get(&short);
    Job {
        name: s("name"),
        state: s("state"),
        detail: one_line(&s("detail"), 300),
        needs: one_line(&s("needs"), 400),
        cwd: v["worktreePath"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(String::from)
            .unwrap_or_else(|| s("cwd")),
        session_id: s("sessionId"),
        started: time_of(&v["startedAt"]),
        updated: time_of(&v["updatedAt"]),
        tokens: v["tokens"].as_u64().unwrap_or(0),
        tasks: v["inFlight"]["tasks"].as_u64().unwrap_or(0),
        live: l.is_some(),
        busy: l.is_some_and(|l| l.busy),
        background: true,
        short,
    }
}

/// The sessions of `claude agents --json` output: `id` (the short ID), `sessionId`, `name`, `cwd`, `kind`,
/// `state`, `startedAt` (ms), and `pid` and `status` for a running one (V7). `None` when it is not a JSON array.
pub fn parse_agents(text: &str) -> Option<Vec<Job>> {
    let arr: Vec<Value> = serde_json::from_value(crate::util::cli_json(text, '[')?).ok()?;
    let pids: Vec<u32> = arr
        .iter()
        .filter_map(|v| v["pid"].as_u64().and_then(|p| u32::try_from(p).ok()))
        .collect();
    let alive = running(&pids);
    Some(
        arr.iter()
            .filter(|v| v.is_object())
            .map(|v| {
                let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
                let pid = v["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
                let live = pid.is_some_and(|p| alive.contains(&p));
                Job {
                    short: s("id"),
                    name: s("name"),
                    state: s("state"),
                    cwd: s("cwd"),
                    session_id: s("sessionId"),
                    started: time_of(&v["startedAt"]),
                    live,
                    busy: live && v["status"].as_str() == Some("busy"),
                    background: v["kind"].as_str().is_none_or(|k| k == "background"),
                    ..Job::default()
                }
            })
            .collect(),
    )
}

/// Adds what the job state file knows (detail, needs, tokens, tasks, worktree, last update) to a listed job.
pub fn enrich(job: &mut Job, claude_home: &Path) {
    if job.short.is_empty() {
        return;
    }
    let Some(v) = read_json(&claude_home.join("jobs").join(&job.short).join("state.json")) else {
        return;
    };
    let f = parse(&v, &job.short, &HashMap::new());
    if job.session_id.is_empty() {
        job.session_id = f.session_id;
    }
    if job.name.is_empty() {
        job.name = f.name;
    }
    if job.state.is_empty() {
        job.state = f.state;
    }
    job.detail = f.detail;
    job.needs = f.needs;
    job.tokens = f.tokens;
    job.tasks = f.tasks;
    job.updated = f.updated.or(job.updated);
    job.started = job.started.or(f.started);
    if let Some(wt) = v["worktreePath"].as_str().filter(|p| !p.is_empty()) {
        job.cwd = wt.to_string();
    }
}

/// Live first, then newest first, so a restarted session wins.
pub fn sort(jobs: &mut [Job]) {
    jobs.sort_by(|a, b| {
        b.live
            .cmp(&a.live)
            .then(b.updated.or(b.started).cmp(&a.updated.or(a.started)))
    });
}

/// A timestamp given as RFC 3339 text or as epoch milliseconds.
fn time_of(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str().and_then(parse_time).or_else(|| v.as_i64().and_then(millis))
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// The sessions directory of a Claude home, for the transcript lookups of [`ClaudeHome`].
pub(crate) fn projects_dirs(claude_home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(claude_home.join("projects"))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_state_file() {
        let v: Value = serde_json::from_str(
            r#"{"state":"blocked","detail":"all merged\nand pushed","tempo":"idle","tokens":6958157,"name":"acme",
                "sessionId":"4bac125b-7703","daemonShort":"4bac125b","cwd":"C:\\repo","worktreePath":"",
                "needs":"reply go to resume","inFlight":{"tasks":2,"queued":0},
                "updatedAt":"2026-11-01T16:53:18.134Z"}"#,
        )
        .unwrap();
        let mut live = HashMap::new();
        live.insert("4bac125b".to_string(), Live { busy: true });
        let j = parse(&v, "4bac125b", &live);
        assert_eq!(j.name, "acme");
        assert_eq!(j.cwd, "C:\\repo");
        assert_eq!(j.detail, "all merged and pushed");
        assert!(j.live && j.busy);
        assert!(j.needs_input(), "blocked waits on the owner");
        assert_eq!(j.needs, "reply go to resume");
        assert_eq!(j.tasks, 2);
        assert_eq!(j.tokens, 6_958_157);
    }

    #[test]
    fn claude_agents_json_maps_to_jobs() {
        let text = r#"[{"id":"1b83faf0","sessionId":"1b83faf0-aaaa","name":"acme","cwd":"C:\\acme","kind":"background",
            "state":"done","startedAt":1762000000000},
            {"id":"4bac125b","sessionId":"4bac125b-bbbb","name":"acme 2","cwd":"/w","kind":"interactive","state":"working",
             "startedAt":1762000500000,"pid":4294967294,"status":"busy"}]"#;
        let jobs = parse_agents(text).unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].short, "1b83faf0");
        assert_eq!(jobs[0].session_id, "1b83faf0-aaaa");
        assert!(jobs[0].background && jobs[0].finished() && !jobs[0].live);
        assert_eq!(jobs[0].started, millis(1_762_000_000_000));
        assert!(!jobs[1].background);
        assert!(!jobs[1].live, "a pid that runs no process is not live");
        assert!(!jobs[1].busy);
        assert!(parse_agents("not json").is_none());
        assert!(parse_agents("{}").is_none());
    }

    #[test]
    fn claude_jobs_enrich_and_sort() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("jobs").join("1b83faf0");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("state.json"),
            r#"{"state":"blocked","needs":"answer Q3","tokens":12,"inFlight":{"tasks":1},
                "worktreePath":"C:\\wt","updatedAt":"2026-11-01T16:53:18Z"}"#,
        )
        .unwrap();
        let mut jobs = parse_agents(
            r#"[{"id":"1b83faf0","sessionId":"s1","state":"blocked","startedAt":1762000000000},
                {"id":"0000aaaa","sessionId":"s2","state":"working","startedAt":1800000000000}]"#,
        )
        .unwrap();
        for j in &mut jobs {
            enrich(j, home.path());
        }
        assert_eq!(jobs[0].needs, "answer Q3");
        assert_eq!(jobs[0].cwd, "C:\\wt");
        assert_eq!(jobs[0].tasks, 1);
        sort(&mut jobs);
        assert_eq!(jobs[0].short, "0000aaaa", "newest first");

        let read = read_jobs(home.path(), 36_500);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].short, "1b83faf0", "the folder names the job");
        assert!(read_jobs(home.path(), 0).is_empty(), "an old, dead job is not recent");
    }
}
