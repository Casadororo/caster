//! caster-claude: the Claude Code provider and the `measure.*` ops (architecture §7.7).
//!
//! This is the only crate that reads Claude Code data (files under the Claude home, credentials, transcripts,
//! the output of the `claude` CLI) or spawns `claude` (architecture §2). Other crates reach it through the
//! provider traits of caster-op, which the `caster` lib wires to the types here:
//!
//! - [`ClaudeSessions`] (`SessionSource`): `claude agents --json`, with the job state files as the fallback;
//! - [`ClaudeTranscripts`] (`TranscriptSource`): costs and idle times of transcripts;
//! - [`ClaudePlugins`] (`PluginSource`): every `claude plugin …` call;
//! - [`ClaudeLauncher`] (`SessionLauncher`): `claude --bg`;
//! - [`ClaudeQuota`] (`QuotaSource`): the usage windows, from the pinned host only (R-CRED-01).
//!
//! For the desktop app it also serves a session's conversation as `caster.session.feed/1` ([`feed`]) and the
//! hand-off of a message the owner sends himself ([`attach`]: the text made safe to paste, and a console window
//! running `claude attach`).
//!
//! It depends on caster-contracts and caster-op only, so it has its own small process helper and its own pinned
//! HTTP client.

pub mod attach;
mod cli;
pub mod context;
pub mod cost;
pub mod feed;
pub mod forks;
pub mod headless;
pub mod launch;
mod ops;
pub mod orchestrator;
pub mod plugins;
mod proc;
pub mod quota;
pub mod sessions;
pub mod subagents;
pub mod targets;
pub mod timeline;
pub mod transcript;
mod util;

pub use ops::*;

use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::config::UserConfig;
use caster_contracts::economy::Usage;
use caster_contracts::measure::AgentCost;
use caster_contracts::session::{LaunchRequest, LaunchedSession, SessionInfo, SubagentInfo};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{EnvFacts, PluginSource, QuotaSource, SessionLauncher, SessionSource, TranscriptSource};
use cli::Call;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long `claude agents --json` may take.
const AGENTS_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a quick `claude plugin` call (list, validate) may take.
const PLUGIN_QUICK_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a `claude plugin` call that may fetch (marketplace add, install, update) may take.
const PLUGIN_FETCH_TIMEOUT: Duration = Duration::from_secs(300);
/// How long `claude --bg` may take to print its ID.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
/// "Every job": the age limit used when finished sessions are asked for.
const ALL_DAYS: i64 = 36_500;

/// The Claude Code home: `$CLAUDE_CONFIG_DIR`, else the user config's `[claude] home`, else `~/.claude`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeHome {
    pub root: PathBuf,
}

impl ClaudeHome {
    /// Resolves the home; the environment is read through `env` (§2). `~` expands against the user's home;
    /// with no home known at all the root is a path that does not exist, so nothing is read.
    pub fn locate(user: &UserConfig, env: &EnvFacts) -> Self {
        let home = env.home().or_else(dirs::home_dir);
        let resolve = |raw: &str| caster_op::expand_home(raw, home.as_deref()).unwrap_or_else(|| PathBuf::from(raw));
        if let Some(dir) = env.get("CLAUDE_CONFIG_DIR").map(str::trim).filter(|d| !d.is_empty()) {
            return Self { root: resolve(dir) };
        }
        let configured = user.claude.home.trim();
        if !configured.is_empty() {
            return Self {
                root: resolve(configured),
            };
        }
        Self {
            root: home.map_or_else(|| PathBuf::from("~/.claude"), |h| h.join(".claude")),
        }
    }

    /// Whether a configured home names the default location, `~/.claude` (with either separator), which a user
    /// config leaves empty.
    pub fn is_default(configured: &str) -> bool {
        matches!(configured.trim(), "~/.claude" | "~\\.claude")
    }

    /// A home at a known root.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<root>/projects`: one folder per working directory, holding its sessions' transcripts.
    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    /// `<root>/jobs`: one folder per background job, holding `state.json`.
    pub fn jobs_dir(&self) -> PathBuf {
        self.root.join("jobs")
    }

    /// A session's transcript, `<root>/projects/<project>/<session>.jsonl`, when it exists.
    pub fn transcript(&self, session_id: &str) -> Option<PathBuf> {
        if !safe_id(session_id) {
            return None;
        }
        self.project_dirs()
            .into_iter()
            .map(|d| d.join(format!("{session_id}.jsonl")))
            .find(|p| p.is_file())
    }

    /// A session's folder, `<root>/projects/<project>/<session>/`, which holds its `subagents/`.
    pub fn session_dir(&self, session_id: &str) -> Option<PathBuf> {
        if !safe_id(session_id) {
            return None;
        }
        self.project_dirs()
            .into_iter()
            .map(|d| d.join(session_id))
            .find(|p| p.is_dir())
    }

    /// A subagent's transcript, `<root>/projects/<project>/<session>/subagents/agent-<id>.jsonl`, when it exists.
    pub fn subagent_transcript(&self, agent_id: &str) -> Option<PathBuf> {
        let id = agent_id.strip_prefix("agent-").unwrap_or(agent_id);
        if !safe_id(id) {
            return None;
        }
        let name = format!("agent-{id}.jsonl");
        self.session_dirs()
            .into_iter()
            .map(|s| s.join("subagents").join(&name))
            .find(|p| p.is_file())
    }

    /// Every project folder.
    pub fn project_dirs(&self) -> Vec<PathBuf> {
        sessions::projects_dirs(&self.root)
    }

    /// Every session folder of every project.
    pub fn session_dirs(&self) -> Vec<PathBuf> {
        self.project_dirs()
            .into_iter()
            .flat_map(|p| {
                std::fs::read_dir(p)
                    .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>())
                    .unwrap_or_default()
            })
            .collect()
    }
}

/// A session, job or agent ID that is safe to put in a path: letters, digits, `-` and `_` only.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Sessions from `claude agents --json --all`, with `jobs/*/state.json` as the fallback.
#[derive(Debug, Clone)]
pub struct ClaudeSessions {
    home: ClaudeHome,
    cli: String,
    recent_days: i64,
}

impl ClaudeSessions {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(home: ClaudeHome, cli: impl Into<String>) -> Self {
        Self {
            home,
            cli: cli.into(),
            recent_days: sessions::RECENT_DAYS,
        }
    }

    /// How far back unfinished jobs and subagents are listed (the user config's `[cockpit] recent_days`).
    pub fn with_recent_days(mut self, days: i64) -> Self {
        self.recent_days = days.max(0);
        self
    }

    pub fn home(&self) -> &ClaudeHome {
        &self.home
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }

    /// The jobs: from the CLI, enriched with their state files, else from the state files alone.
    pub fn jobs(&self, all: bool) -> Result<Vec<sessions::Job>, CasterError> {
        let mut args = vec!["agents", "--json"];
        if all {
            args.push("--all");
        }
        let listed = cli::run(&self.cli, &Call::new(&args), AGENTS_TIMEOUT)
            .ok()
            .filter(|done| done.success)
            .and_then(|done| sessions::parse_agents(&done.stdout_text()));
        if let Some(mut jobs) = listed {
            for j in &mut jobs {
                sessions::enrich(j, &self.home.root);
            }
            sessions::sort(&mut jobs);
            return Ok(jobs);
        }
        if !self.home.root.is_dir() {
            return Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                "claude agents failed and the Claude home holds no job state",
            ));
        }
        let mut jobs = sessions::read_jobs(&self.home.root, if all { ALL_DAYS } else { self.recent_days });
        if !all {
            jobs.retain(|j| j.live || !j.finished());
        }
        Ok(jobs)
    }
}

impl SessionSource for ClaudeSessions {
    fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError> {
        Ok(self.jobs(all)?.iter().map(|j| j.info(Some(&self.home))).collect())
    }

    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError> {
        if !safe_id(session_id) {
            return Err(CasterError::new(ErrorCode::Usage, "not a session ID"));
        }
        Ok(subagents::read(&self.home, session_id, self.recent_days))
    }
}

/// Transcript costs and idle times.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeTranscripts;

impl TranscriptSource for ClaudeTranscripts {
    fn cost(&self, path: &Path) -> Result<AgentCost, CasterError> {
        cost::agent_cost(path)
    }

    fn idle_minutes(&self, path: &Path) -> Option<f64> {
        transcript::idle_minutes(path, chrono::Utc::now())
    }

    fn texts(&self, path: &Path) -> Vec<String> {
        transcript::texts(path)
    }
}

/// Every `claude plugin …` call: list, marketplace add and remove, install, update, uninstall, validate.
#[derive(Debug, Clone)]
pub struct ClaudePlugins {
    cli: String,
}

impl ClaudePlugins {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(cli: impl Into<String>) -> Self {
        Self { cli: cli.into() }
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }
}

impl PluginSource for ClaudePlugins {
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError> {
        let call = Call::new(&["plugin", "list", "--json"]);
        let done = cli::run_ok(&self.cli, &call, PLUGIN_QUICK_TIMEOUT)?;
        plugins::parse_list(&done.stdout_text()).ok_or_else(|| {
            CasterError::new(
                ErrorCode::ProviderUnavailable,
                "claude plugin list printed no JSON list",
            )
        })
    }

    fn marketplace_add(&self, source: &str, scope: Scope) -> Result<(), CasterError> {
        let scope = plugins::scope_word(scope)?;
        let call = Call::new(&["plugin", "marketplace", "add", source, "--scope", scope]);
        cli::run_ok(&self.cli, &call, PLUGIN_FETCH_TIMEOUT).map(drop)
    }

    fn marketplace_remove(&self, name: &str) -> Result<(), CasterError> {
        let call = Call::new(&["plugin", "marketplace", "remove", name]);
        cli::run_ok(&self.cli, &call, PLUGIN_QUICK_TIMEOUT).map(drop)
    }

    fn install(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError> {
        let scope = plugins::scope_word(scope)?;
        let call = Call::new(&["plugin", "install", plugin, "--scope", scope]).cwd(Some(cwd));
        cli::run_ok(&self.cli, &call, PLUGIN_FETCH_TIMEOUT).map(drop)
    }

    fn update(&self, plugin: &str) -> Result<(), CasterError> {
        let call = Call::new(&["plugin", "update", plugin]);
        cli::run_ok(&self.cli, &call, PLUGIN_FETCH_TIMEOUT).map(drop)
    }

    fn uninstall(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError> {
        let scope = plugins::scope_word(scope)?;
        let call = Call::new(&["plugin", "uninstall", plugin, "--scope", scope]).cwd(Some(cwd));
        cli::run_ok(&self.cli, &call, PLUGIN_QUICK_TIMEOUT).map(drop)
    }

    fn validate(&self, dir: &Path) -> Result<Vec<String>, CasterError> {
        let target = dir.to_string_lossy();
        let call = Call::new(&["plugin", "validate", "--json", &target]);
        let done = cli::run(&self.cli, &call, PLUGIN_QUICK_TIMEOUT)?;
        match plugins::parse_validate(&done.stdout_text()) {
            Some(findings) => Ok(findings),
            None if done.success => Ok(Vec::new()),
            None => Ok(vec![format!("error: {}", done.first_error_line())]),
        }
    }
}

/// `claude --bg "<prompt>"` with the given environment (`caster up`).
#[derive(Debug, Clone)]
pub struct ClaudeLauncher {
    cli: String,
}

impl ClaudeLauncher {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(cli: impl Into<String>) -> Self {
        Self { cli: cli.into() }
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }
}

impl SessionLauncher for ClaudeLauncher {
    fn up(&self, req: &LaunchRequest) -> Result<LaunchedSession, CasterError> {
        let argv = launch::argv(req)?;
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let cwd = Some(req.cwd.trim()).filter(|c| !c.is_empty()).map(Path::new);
        let call = Call::new(&args).cwd(cwd).env(&req.env);
        let done = cli::run_ok(&self.cli, &call, LAUNCH_TIMEOUT)?;
        let short = launch::parse_short_id(&done.stdout_text())
            .ok_or_else(|| CasterError::new(ErrorCode::ProviderUnavailable, "claude --bg printed no session ID"))?;
        let mut s = LaunchedSession::default();
        s.short_id = short;
        s.name = req.name.clone().filter(|n| !n.trim().is_empty());
        Ok(s)
    }
}

/// The Claude quota: the token read at fetch time from the CLI's own store, wrapped in `Secret`, sent only to
/// the pinned host over https with no redirects; errors are fixed strings (see [`quota`]).
#[derive(Debug, Clone)]
pub struct ClaudeQuota {
    home: ClaudeHome,
    endpoint: quota::Endpoint,
}

impl ClaudeQuota {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(home: ClaudeHome) -> Self {
        Self {
            home,
            endpoint: quota::Endpoint::default(),
        }
    }

    pub fn home(&self) -> &ClaudeHome {
        &self.home
    }
}

impl QuotaSource for ClaudeQuota {
    fn name(&self) -> &str {
        "claude"
    }

    fn read(&self) -> Result<Usage, CasterError> {
        self.fetch()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(vars: &[(&str, &str)]) -> EnvFacts {
        let vars: BTreeMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        EnvFacts::from_vars(vars, false, false)
    }

    #[test]
    fn claude_home_precedence() {
        let home = if cfg!(windows) { "C:/Users/u" } else { "/home/u" };
        let mut user = UserConfig::default();
        let at = |e: &EnvFacts, u: &UserConfig| ClaudeHome::locate(u, e).root;
        assert_eq!(at(&env(&[("HOME", home)]), &user), Path::new(home).join(".claude"));
        user.claude.home = "~/alt-claude".into();
        assert_eq!(at(&env(&[("HOME", home)]), &user), Path::new(home).join("alt-claude"));
        let dir = if cfg!(windows) { "D:/cc" } else { "/cc" };
        assert_eq!(
            at(&env(&[("HOME", home), ("CLAUDE_CONFIG_DIR", dir)]), &user),
            PathBuf::from(dir),
            "the variable wins over the config"
        );
        assert_eq!(
            at(&env(&[("HOME", home), ("CLAUDE_CONFIG_DIR", "  ")]), &user),
            Path::new(home).join("alt-claude"),
            "an empty variable is unset"
        );
    }

    #[test]
    fn claude_home_paths_refuse_unsafe_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let s = tmp.path().join("projects").join("p").join("s1");
        std::fs::create_dir_all(s.join("subagents")).unwrap();
        std::fs::write(tmp.path().join("projects").join("p").join("s1.jsonl"), "{}\n").unwrap();
        std::fs::write(s.join("subagents").join("agent-a1.jsonl"), "{}\n").unwrap();
        let h = ClaudeHome::at(tmp.path());
        assert_eq!(
            h.transcript("s1"),
            Some(tmp.path().join("projects").join("p").join("s1.jsonl"))
        );
        assert_eq!(h.session_dir("s1"), Some(s.clone()));
        assert_eq!(
            h.subagent_transcript("a1"),
            Some(s.join("subagents").join("agent-a1.jsonl"))
        );
        assert_eq!(h.subagent_transcript("agent-a1"), h.subagent_transcript("a1"));
        for bad in ["", "..", "../s1", "s1/../s1", "a b", "p\\s1"] {
            assert!(!safe_id(bad), "{bad}");
            assert_eq!(h.transcript(bad), None);
            assert_eq!(h.session_dir(bad), None);
        }
        assert_eq!(h.transcript("nope"), None);
    }

    #[test]
    fn claude_sessions_fall_back_to_job_state_files() {
        let tmp = tempfile::tempdir().unwrap();
        let job = tmp.path().join("jobs").join("1b83faf0");
        std::fs::create_dir_all(&job).unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        std::fs::write(
            job.join("state.json"),
            format!(
                r#"{{"state":"working","sessionId":"1b83faf0-aaaa","name":"acme","cwd":"/w","updatedAt":"{now}"}}"#
            ),
        )
        .unwrap();
        let done = tmp.path().join("jobs").join("0000aaaa");
        std::fs::create_dir_all(&done).unwrap();
        std::fs::write(
            done.join("state.json"),
            format!(r#"{{"state":"done","sessionId":"0000aaaa-bbbb","updatedAt":"{now}"}}"#),
        )
        .unwrap();
        let s = ClaudeSessions::new(ClaudeHome::at(tmp.path()), "caster-claude-no-such-cli-for-tests");
        let active = s.sessions(false).unwrap();
        assert_eq!(active.len(), 1, "a finished job is not active");
        assert_eq!(active[0].short_id, "1b83faf0");
        assert_eq!(active[0].session_id, "1b83faf0-aaaa");
        assert!(active[0].background);
        assert_eq!(s.sessions(true).unwrap().len(), 2);
        assert!(s.subagents("1b83faf0-aaaa").unwrap().is_empty());
        assert_eq!(s.subagents("../x").unwrap_err().code, ErrorCode::Usage);

        let gone = ClaudeSessions::new(
            ClaudeHome::at(tmp.path().join("missing")),
            "caster-claude-no-such-cli-for-tests",
        );
        assert_eq!(gone.sessions(false).unwrap_err().code, ErrorCode::ProviderUnavailable);
    }
}
