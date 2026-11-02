//! Subagents (lanes, reviewers, mergers, brief writers) of the jobs, from
//! `<claude_home>/projects/<project>/<session>/subagents/agent-<id>.{meta.json,jsonl}`. Only the tail of each
//! transcript is read, and only when the file changed since the last round.

use super::{first_line, mtime, one_line, parse_time, tail};
use crate::model::{Agent, AgentStatus, Job};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How long without a new line before a running agent counts as stalled.
const STALL_MINUTES: i64 = 20;

#[derive(Default)]
pub struct AgentReader {
    cache: HashMap<PathBuf, (u64, Option<DateTime<Utc>>, Agent)>,
    session_dirs: HashMap<String, Option<PathBuf>>,
}

impl AgentReader {
    pub fn read(&mut self, claude_home: &Path, jobs: &[Job], recent_days: i64) -> Vec<Agent> {
        let cutoff = Utc::now() - Duration::days(recent_days);
        let mut out = Vec::new();
        for job in jobs {
            let Some(dir) = self.session_dir(claude_home, &job.session_id) else {
                continue;
            };
            let Ok(entries) = std::fs::read_dir(dir.join("subagents")) else {
                continue;
            };
            for e in entries.flatten() {
                let p = e.path();
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                if !(name.starts_with("agent-") && name.ends_with(".jsonl")) {
                    continue;
                }
                let modified = mtime(&p);
                if modified.is_some_and(|t| t < cutoff) {
                    continue;
                }
                let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let meta = p.with_file_name(name.replace(".jsonl", ".meta.json"));
                let meta_m = mtime(&meta);
                if let Some((l, mm, a)) = self.cache.get(&p)
                    && *l == len
                    && *mm == meta_m
                {
                    out.push(refresh_status(a.clone()));
                    continue;
                }
                let agent = read_agent(&p, &meta, &job.short);
                self.cache.insert(p, (len, meta_m, agent.clone()));
                out.push(agent);
            }
        }
        out.sort_by(|a, b| a.status.cmp(&b.status).then(b.last.cmp(&a.last)));
        out
    }

    fn session_dir(&mut self, claude_home: &Path, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() {
            return None;
        }
        self.session_dirs
            .entry(session_id.to_string())
            .or_insert_with(|| {
                std::fs::read_dir(claude_home.join("projects"))
                    .ok()?
                    .flatten()
                    .map(|e| e.path().join(session_id))
                    .find(|p| p.is_dir())
            })
            .clone()
    }
}

/// A cached agent ages from running to stalled without a file change.
fn refresh_status(mut a: Agent) -> Agent {
    if a.status == AgentStatus::Running
        && a.last
            .is_some_and(|t| Utc::now() - t > Duration::minutes(STALL_MINUTES))
    {
        a.status = AgentStatus::Stalled;
    }
    a
}

pub fn read_agent(jsonl: &Path, meta: &Path, job: &str) -> Agent {
    let meta: Value = std::fs::read_to_string(meta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let first: Value = first_line(jsonl)
        .ok()
        .and_then(|l| serde_json::from_str(&l).ok())
        .unwrap_or(Value::Null);
    let lines: Vec<Value> = tail(jsonl, 256 * 1024)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut a = Agent {
        id: jsonl
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .trim_start_matches("agent-")
            .to_string(),
        job: job.to_string(),
        description: meta["description"].as_str().unwrap_or("").to_string(),
        model: meta["model"].as_str().unwrap_or("").to_string(),
        status: AgentStatus::Running,
        cwd: first["cwd"].as_str().unwrap_or("").to_string(),
        branch: first["gitBranch"].as_str().unwrap_or("").to_string(),
        started: first["timestamp"].as_str().and_then(parse_time),
        last: None,
        context: 0,
        turns: 0,
        activity: String::new(),
    };
    summarize(&mut a, &lines, meta["finished"].as_bool().unwrap_or(false));
    a
}

/// Fills last activity, context, turns, the latest cwd and branch, and the status from transcript lines.
pub fn summarize(a: &mut Agent, lines: &[Value], finished: bool) {
    let mut last_error = false;
    for v in lines {
        if let Some(t) = v["timestamp"].as_str().and_then(parse_time) {
            a.last = Some(t);
        }
        if let Some(c) = v["cwd"].as_str() {
            a.cwd = c.to_string();
        }
        if let Some(b) = v["gitBranch"].as_str() {
            a.branch = b.to_string();
        }
        if v["type"] != "assistant" {
            continue;
        }
        let msg = &v["message"];
        last_error = v["isApiErrorMessage"].as_bool().unwrap_or(false) || v["error"].is_string();
        if let Some(m) = msg["model"].as_str().filter(|m| !m.starts_with('<')) {
            a.model = m.to_string();
        }
        let u = &msg["usage"];
        let ctx = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
            .iter()
            .map(|k| u[*k].as_u64().unwrap_or(0))
            .sum::<u64>();
        if ctx > 0 {
            a.context = ctx;
            a.turns += 1;
        }
        if let Some(blocks) = msg["content"].as_array() {
            for b in blocks {
                match b["type"].as_str() {
                    Some("text") => {
                        let t = b["text"].as_str().unwrap_or("");
                        if !t.trim().is_empty() {
                            a.activity = one_line(t, 220);
                        }
                    }
                    Some("tool_use") => a.activity = describe_tool(b),
                    _ => {}
                }
            }
        }
    }
    a.status = if finished {
        AgentStatus::Done
    } else if last_error {
        AgentStatus::Cut
    } else if a
        .last
        .is_some_and(|t| Utc::now() - t > Duration::minutes(STALL_MINUTES))
    {
        AgentStatus::Stalled
    } else {
        AgentStatus::Running
    };
}

/// "→ Bash: Run the drills" for a tool_use block; a handback shows as "✓ <its message>".
pub fn describe_tool(b: &Value) -> String {
    let name = b["name"].as_str().unwrap_or("tool");
    let i = &b["input"];
    if name == "SubagentHandback" {
        return one_line(&format!("✓ {}", i["message"].as_str().unwrap_or("handed back")), 220);
    }
    let what = i["description"]
        .as_str()
        .or(i["command"].as_str())
        .or(i["file_path"].as_str())
        .or(i["pattern"].as_str())
        .or(i["to"].as_str())
        .or(i["query"].as_str())
        .or(i["prompt"].as_str())
        .unwrap_or("");
    if what.is_empty() {
        return format!("→ {name}");
    }
    one_line(&format!("→ {name}: {what}"), 220)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> Agent {
        Agent {
            id: "a1".into(),
            job: "j".into(),
            description: "Lane G21-S2 MPFB2 bodies".into(),
            model: "opus".into(),
            status: AgentStatus::Running,
            cwd: String::new(),
            branch: String::new(),
            started: None,
            last: None,
            context: 0,
            turns: 0,
            activity: String::new(),
        }
    }

    fn lines(s: &str) -> Vec<Value> {
        s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    #[test]
    fn last_tool_call_and_context() {
        let now = Utc::now().to_rfc3339();
        let l = lines(&format!(
            r#"{{"type":"user","timestamp":"{now}","cwd":"C:\\wt","gitBranch":"worktree-agent-a1","message":{{"role":"user","content":"go"}}}}
{{"type":"assistant","timestamp":"{now}","message":{{"model":"claude-opus-5-5","usage":{{"input_tokens":10,"cache_read_input_tokens":1000,"cache_creation_input_tokens":5}},"content":[{{"type":"text","text":"Running the drills."}},{{"type":"tool_use","name":"Bash","input":{{"command":"./dev drills","description":"Run the drills"}}}}]}}}}"#
        ));
        let mut a = agent();
        summarize(&mut a, &l, false);
        assert_eq!(a.status, AgentStatus::Running);
        assert_eq!(a.context, 1015);
        assert_eq!(a.turns, 1);
        assert_eq!(a.activity, "→ Bash: Run the drills");
        assert_eq!(a.branch, "worktree-agent-a1");
        assert_eq!(a.model, "claude-opus-5-5");
        assert_eq!(a.role(), "lane");
    }

    #[test]
    fn api_error_last_means_cut_and_meta_finished_means_done() {
        let now = Utc::now().to_rfc3339();
        let l = lines(&format!(
            r#"{{"type":"assistant","timestamp":"{now}","isApiErrorMessage":true,"message":{{"model":"<synthetic>","content":[{{"type":"text","text":"You've hit your 5-hour limit"}}]}}}}"#
        ));
        let mut a = agent();
        summarize(&mut a, &l, false);
        assert_eq!(a.status, AgentStatus::Cut);
        assert_eq!(a.model, "opus");
        summarize(&mut a, &l, true);
        assert_eq!(a.status, AgentStatus::Done);
    }

    #[test]
    fn old_activity_is_stalled() {
        let old = (Utc::now() - Duration::hours(2)).to_rfc3339();
        let l = lines(&format!(
            r#"{{"type":"assistant","timestamp":"{old}","message":{{"content":[{{"type":"text","text":"waiting"}}]}}}}"#
        ));
        let mut a = agent();
        summarize(&mut a, &l, false);
        assert_eq!(a.status, AgentStatus::Stalled);
    }
}
