//! The subagents of a session, from `<claude home>/projects/<project>/<session>/subagents/agent-<id>.jsonl` and
//! the `agent-<id>.meta.json` beside it. Only the tail of each transcript is read, and the reader keeps what it
//! read so a transcript that did not change is not read again (the legacy terminal UI's `agents.rs`).

use crate::ClaudeHome;
use crate::util::{context_tokens, display_path, first_line, mtime, one_line, parse_time, tail};
use caster_contracts::session::SubagentInfo;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How long without a new line before a running agent counts as stalled (`[lane] stall_min`'s default).
pub const STALL_MINUTES: i64 = 20;
/// How much of a subagent transcript's end is read.
const TAIL_BYTES: u64 = 256 * 1024;

/// What a subagent is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    #[default]
    Running,
    Cut,
    Stalled,
    Done,
}

impl AgentStatus {
    /// The word of [`SubagentInfo::status`]: `working`, `cut`, `stalled` or `done`.
    pub fn as_str(self) -> &'static str {
        match self {
            AgentStatus::Running => "working",
            AgentStatus::Cut => "cut",
            AgentStatus::Stalled => "stalled",
            AgentStatus::Done => "done",
        }
    }
}

/// One subagent, with everything the legacy terminal UI shows of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Agent {
    /// The subagent's ID (`agent-<id>.jsonl`); task notifications name it as their task ID.
    pub id: String,
    /// The short ID of the job (or the session ID) it belongs to.
    pub job: String,
    pub description: String,
    /// The agent type from the metadata, for example `caster:lane`; empty when not recorded.
    pub agent_type: String,
    pub model: String,
    pub status: AgentStatus,
    pub cwd: String,
    pub branch: String,
    pub started: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    /// Context size of the last turn (input + cache read + cache write).
    pub context: u64,
    pub turns: u64,
    /// What it did last: its last text, or its last tool call.
    pub activity: String,
    pub transcript: PathBuf,
}

impl Agent {
    /// `lane`, `merge`, `brief`, `review` or `task`: from the agent type when it names a caster agent, else from
    /// the description the orchestrator gave it.
    pub fn role(&self) -> &'static str {
        if let Some(r) = role_of_type(&self.agent_type) {
            return r;
        }
        let d = self.description.to_lowercase();
        if d.starts_with("lane") {
            "lane"
        } else if d.starts_with("merge") {
            "merge"
        } else if d.contains("brief") {
            "brief"
        } else if d.contains("review") {
            "review"
        } else {
            "task"
        }
    }

    /// The provider-neutral form.
    pub fn info(&self) -> SubagentInfo {
        let mut s = SubagentInfo::default();
        s.agent_id = self.id.clone();
        s.agent_type = self.agent_type.clone();
        s.description = self.description.clone();
        s.model = self.model.clone();
        s.status = self.status.as_str().to_string();
        s.cwd = self.cwd.clone();
        s.branch = self.branch.clone();
        s.started = self.started;
        s.last = self.last;
        s.transcript = Some(display_path(&self.transcript));
        s
    }
}

/// The role a caster agent type names (`caster:lane` is `lane`), in the words of [`Agent::role`].
fn role_of_type(agent_type: &str) -> Option<&'static str> {
    let name = agent_type.rsplit(':').next().unwrap_or("").trim();
    match name {
        "lane" | "fixer" => Some("lane"),
        "merger" => Some("merge"),
        "brief-writer" => Some("brief"),
        "reviewer" | "digest" => Some("review"),
        _ => None,
    }
}

/// Reads the subagents of sessions, remembering what it read.
#[derive(Debug, Default)]
pub struct AgentReader {
    cache: HashMap<PathBuf, (u64, Option<DateTime<Utc>>, Agent)>,
    session_dirs: HashMap<String, Option<PathBuf>>,
}

impl AgentReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The subagents of each `(session ID, job name)` active within the last `recent_days`, by status, newest
    /// first.
    pub fn read(&mut self, home: &ClaudeHome, sessions: &[(&str, &str)], recent_days: i64) -> Vec<Agent> {
        let cutoff = Utc::now() - Duration::days(recent_days.clamp(0, 36_500));
        let mut out = Vec::new();
        for (session_id, job) in sessions {
            let Some(dir) = self.session_dir(home, session_id) else {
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
                let meta = meta_path(&p);
                let meta_m = mtime(&meta);
                if let Some((l, mm, a)) = self.cache.get(&p)
                    && *l == len
                    && *mm == meta_m
                {
                    out.push(refresh_status(a.clone()));
                    continue;
                }
                let agent = read_agent(&p, &meta, job);
                self.cache.insert(p, (len, meta_m, agent.clone()));
                out.push(agent);
            }
        }
        out.sort_by(|a, b| a.status.cmp(&b.status).then(b.last.cmp(&a.last)));
        out
    }

    fn session_dir(&mut self, home: &ClaudeHome, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() {
            return None;
        }
        let found = self
            .session_dirs
            .entry(session_id.to_string())
            .or_insert_with(|| home.session_dir(session_id))
            .clone();
        // Claude Code can relocate a session; look again when the remembered folder is gone.
        if found.as_ref().is_some_and(|d| !d.is_dir()) {
            let again = home.session_dir(session_id);
            self.session_dirs.insert(session_id.to_string(), again.clone());
            return again;
        }
        found
    }
}

/// The session's subagents active within the last `recent_days`.
pub fn read(home: &ClaudeHome, session_id: &str, recent_days: i64) -> Vec<SubagentInfo> {
    AgentReader::new()
        .read(home, &[(session_id, session_id)], recent_days)
        .iter()
        .map(Agent::info)
        .collect()
}

/// `agent-<id>.meta.json` beside `agent-<id>.jsonl`.
pub fn meta_path(jsonl: &Path) -> PathBuf {
    let name = jsonl.file_name().unwrap_or_default().to_string_lossy();
    jsonl.with_file_name(name.replace(".jsonl", ".meta.json"))
}

/// A subagent's metadata: description, model, agent type and whether it finished.
pub fn read_meta(meta: &Path) -> Value {
    std::fs::read_to_string(meta)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// The agent type a metadata object records, under the names Claude Code has used.
pub fn agent_type_of(meta: &Value) -> String {
    ["agentType", "agent_type", "subagentType", "subagent_type"]
        .iter()
        .find_map(|k| meta[*k].as_str())
        .unwrap_or("")
        .to_string()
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

/// One subagent from its transcript's first line and tail, and its metadata.
pub fn read_agent(jsonl: &Path, meta: &Path, job: &str) -> Agent {
    let meta = read_meta(meta);
    let first: Value = first_line(jsonl)
        .ok()
        .and_then(|l| serde_json::from_str(&l).ok())
        .unwrap_or(Value::Null);
    let lines: Vec<Value> = tail(jsonl, TAIL_BYTES)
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
        agent_type: agent_type_of(&meta),
        model: meta["model"].as_str().unwrap_or("").to_string(),
        status: AgentStatus::Running,
        cwd: first["cwd"].as_str().unwrap_or("").to_string(),
        branch: first["gitBranch"].as_str().unwrap_or("").to_string(),
        started: first["timestamp"].as_str().and_then(parse_time),
        transcript: jsonl.to_path_buf(),
        ..Agent::default()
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
        let ctx = context_tokens(&msg["usage"]);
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

/// `→ Bash: Run the drills` for a tool_use block; a handback shows as `✓ <its message>`.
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
            description: "Lane A1-S2 config parser".into(),
            model: "opus".into(),
            ..Agent::default()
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

    #[test]
    fn claude_subagents_read_a_session() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("projects").join("p").join("s1").join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let now = Utc::now().to_rfc3339();
        std::fs::write(
            dir.join("agent-a1.jsonl"),
            format!(
                "{{\"type\":\"user\",\"timestamp\":\"{now}\",\"cwd\":\"/wt\",\"gitBranch\":\"b\"}}\n\
                 {{\"type\":\"assistant\",\"timestamp\":\"{now}\",\"message\":{{\"usage\":{{\"input_tokens\":3}},\"content\":[]}}}}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("agent-a1.meta.json"),
            r#"{"description":"Review A1","agentType":"caster:reviewer","model":"sonnet"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "not an agent").unwrap();
        let home = ClaudeHome {
            root: tmp.path().to_path_buf(),
        };
        let got = read(&home, "s1", 3);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agent_id, "a1");
        assert_eq!(got[0].agent_type, "caster:reviewer");
        assert_eq!(got[0].status, "working");
        assert_eq!(got[0].cwd, "/wt");
        assert!(read(&home, "nope", 3).is_empty());

        let mut reader = AgentReader::new();
        let first = reader.read(&home, &[("s1", "job")], 3);
        assert_eq!(first[0].role(), "review");
        assert_eq!(
            reader.read(&home, &[("s1", "job")], 3),
            first,
            "unchanged files come from the cache"
        );
    }
}
