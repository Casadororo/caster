//! Where waggle looks. Defaults fit the cinderhive machine; `%APPDATA%\waggle\config.toml` overrides any key
//! (`waggle --init-config` writes the template). Paths may start with `~`.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Project name shown in the title bar.
    pub project: String,
    /// Claude Code's data folder (sessions, jobs, projects, credentials).
    pub claude_home: String,
    /// The orchestrator's background job: its name (as `claude --bg` shows it) or its short id.
    pub orchestrator: String,
    /// The share of the weekly Claude limit one 5 h window may use (methodology section 5).
    pub window_budget: f64,
    /// The main repository: lane worktrees live under it.
    pub repo: String,
    /// The integration branch every slice merges into.
    pub integration_branch: String,
    /// The worktree that has the integration branch checked out (relative to `repo` or absolute).
    pub integration_worktree: String,
    /// The orchestrator's ops folder: `<id>_review.md`, `queue_*.md` and the owner's questions file.
    pub ops_dir: String,
    /// The owner's questions file inside `ops_dir`.
    pub questions_file: String,
    /// The Kimi clone (`kimi/<ID>` branches, `build/kimi/<ID>.summary.json`).
    pub kimi_clone: String,
    /// The Kimi CLI's data folder (credentials, device_id, config.toml).
    pub kimi_home: String,
    /// Agents, jobs and Kimi runs older than this many days drop out of the lists (unless still open).
    pub recent_days: i64,
    /// Seconds between local refreshes (files, git).
    pub refresh_secs: u64,
    /// Seconds between quota requests (Claude and Kimi endpoints).
    pub quota_secs: u64,
    /// What the work is heading for, shown after the project name ("alpha 0.1").
    pub milestone: String,
    /// How far back the work is read: slices and their stages, the study commits that plan slices, the IDs known.
    pub plan_days: i64,
    /// The work map's areas, in order: a name and the ID groups it holds ("G28", or "D" for D1, D2 ...). An area
    /// with no groups takes every slice the others do not.
    pub areas: Vec<Area>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Area {
    pub name: String,
    #[serde(default)]
    pub groups: Vec<String>,
}

impl Area {
    fn new(name: &str, groups: &[&str]) -> Self {
        Self {
            name: name.into(),
            groups: groups.iter().map(|g| g.to_string()).collect(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            project: "cinderhive".into(),
            claude_home: "~/.claude".into(),
            orchestrator: "cinderhive".into(),
            window_budget: 17.0,
            repo: "C:/path/to/cinderhive".into(),
            integration_branch: "worktree-foundation".into(),
            integration_worktree: ".claude/worktrees/foundation".into(),
            ops_dir: "~/.claude/jobs/4bac125b/tmp".into(),
            questions_file: "perguntas_marco1.md".into(),
            kimi_clone: "C:/path/to/cinderhive-kimi".into(),
            kimi_home: "~/.kimi-code-cinderhive".into(),
            recent_days: 3,
            refresh_secs: 2,
            quota_secs: 300,
            milestone: "alpha 0.1".into(),
            plan_days: 30,
            areas: vec![
                Area::new("enemies", &["G28"]),
                Area::new("bodies", &["G21"]),
                Area::new("maps and kits", &["G29", "G30"]),
                Area::new("ranged and bots", &["G20"]),
                Area::new("systems", &[]),
                Area::new("delivery", &["D"]),
            ],
        }
    }
}

pub const TEMPLATE: &str = r#"# waggle configuration. Every key is optional; the defaults are shown.
project = "cinderhive"
claude_home = "~/.claude"
orchestrator = "cinderhive"
window_budget = 17.0
repo = "C:/path/to/cinderhive"
integration_branch = "worktree-foundation"
integration_worktree = ".claude/worktrees/foundation"
ops_dir = "~/.claude/jobs/4bac125b/tmp"
questions_file = "perguntas_marco1.md"
kimi_clone = "C:/path/to/cinderhive-kimi"
kimi_home = "~/.kimi-code-cinderhive"
recent_days = 3
refresh_secs = 2
quota_secs = 300
milestone = "alpha 0.1"
plan_days = 30

# The work map's areas, in order. groups: the ID groups an area holds; an area without groups takes the rest.
[[areas]]
name = "enemies"
groups = ["G28"]

[[areas]]
name = "bodies"
groups = ["G21"]

[[areas]]
name = "maps and kits"
groups = ["G29", "G30"]

[[areas]]
name = "ranged and bots"
groups = ["G20"]

[[areas]]
name = "systems"

[[areas]]
name = "delivery"
groups = ["D"]
"#;

impl Config {
    /// The oldest work still read: slices pushed before it drop out of the counts and the map.
    pub fn plan_horizon(&self, now: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Utc> {
        now - chrono::Duration::days(self.plan_days.max(self.recent_days))
    }

    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("waggle").join("config.toml"))
    }

    pub fn data_dir() -> PathBuf {
        dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("waggle")
    }

    pub fn load() -> anyhow::Result<Self> {
        match Self::path() {
            Some(p) if p.exists() => Ok(toml::from_str(&std::fs::read_to_string(&p)?)?),
            _ => Ok(Self::default()),
        }
    }

    pub fn claude_home(&self) -> PathBuf {
        expand(&self.claude_home)
    }
    pub fn repo(&self) -> PathBuf {
        expand(&self.repo)
    }
    pub fn integration_worktree(&self) -> PathBuf {
        let p = expand(&self.integration_worktree);
        if p.is_absolute() { p } else { self.repo().join(p) }
    }
    pub fn ops_dir(&self) -> PathBuf {
        expand(&self.ops_dir)
    }
    pub fn questions_path(&self) -> PathBuf {
        self.ops_dir().join(&self.questions_file)
    }
    pub fn kimi_clone(&self) -> PathBuf {
        expand(&self.kimi_clone)
    }
    pub fn kimi_home(&self) -> PathBuf {
        expand(&self.kimi_home)
    }
}

pub fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\"))
        && let Some(h) = dirs::home_dir()
    {
        return h.join(rest);
    }
    PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses_to_the_defaults() {
        let c: Config = toml::from_str(TEMPLATE).unwrap();
        let d = Config::default();
        assert_eq!(c.repo, d.repo);
        assert_eq!(c.integration_branch, d.integration_branch);
        assert_eq!(c.recent_days, d.recent_days);
        assert_eq!(c.orchestrator, d.orchestrator);
        assert!((c.window_budget - d.window_budget).abs() < 1e-9);
        assert_eq!(c.areas, d.areas);
        assert_eq!(c.milestone, d.milestone);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let c: Config = toml::from_str("project = \"x\"").unwrap();
        assert_eq!(c.project, "x");
        assert_eq!(c.integration_branch, "worktree-foundation");
    }
}
