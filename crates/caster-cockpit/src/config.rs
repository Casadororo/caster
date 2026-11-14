//! What the cockpit shows and where it looks, read from caster's own configuration through `caster::context`
//! (architecture §4, §14): the project's `caster.toml` (its name and milestone, the work map's areas, the ID
//! grammar, the owner's language) and the user config (`[cockpit]`, `[quota]`, `[budget.claude]` and the
//! project's `orchestrator` entry). The cockpit has no config file of its own; its old one is read as a fallback for
//! one release while no user config exists, and converted by `--migrate-config` ([`crate::legacy`]).

use anyhow::{Context as _, anyhow, bail};
use caster_contracts::config::{Area, OwnerGate, ProjectConfig, UserConfig};
use caster_core::ids::IdGrammar;
use caster_core::locale::Locale;
use caster_op::{Ctx, GlobalOpts};
use caster_state::CtxFactory;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a context is reused before the config files are read again.
const CTX_TTL: Duration = Duration::from_secs(30);

/// The user-config keys the cockpit reads (`<config_dir>/caster/config.toml`), with their defaults.
pub const USER_TEMPLATE: &str = r#"[cockpit]
refresh_secs = 5             # seconds between local refreshes (files, git)
recent_days = 3              # sessions, agents and runs older than this drop out, unless still open
plan_days = 30               # how far back the work is read: slices, their stages, the studies that plan them

[quota]
claude = true
refresh_secs = 300           # seconds between quota requests

[budget.claude]
window_share_of_week = 0.0   # the share of the week one 5 h window may use; 0 means uncalibrated

# [projects.<id>]            # written by `caster setup`
# repo = "<the repository>"  # lets the cockpit find the project from anywhere
# orchestrator = "auto"      # or the orchestrator session's name or short ID
"#;

/// The `caster.toml` keys the cockpit reads, with their defaults.
pub const PROJECT_TEMPLATE: &str = r#"[project]
name = ""                    # shown in the title bar (the project ID when empty)
milestone = ""               # what the work is heading for, shown after the name
owner_language = "en"        # the questions file's markers: en, pt-BR, legacy or custom

# The work map's areas, in order. groups: the ID tracks an area holds ("G2", or "D" for D1, D2 ...);
# an area without groups takes every slice the others do not.
[[areas]]
name = "All"
groups = []
"#;

/// The cockpit's settings, resolved from both config files.
#[derive(Debug, Clone)]
pub struct Config {
    /// Shown in the title bar: `[project] name`, else the project ID.
    pub project: String,
    /// What the work is heading for, shown after the project name.
    pub milestone: String,
    /// The work map's areas, in order.
    pub areas: Vec<Area>,
    /// The orchestrator session: `auto` (the session working in the repository), a name or a short ID.
    pub orchestrator: String,
    /// The main checkout.
    pub repo: PathBuf,
    /// The share of the week one 5 h window may use, in percent; `None` while uncalibrated.
    pub window_budget: Option<f64>,
    /// Sessions, agents and runs older than this many days drop out of the lists (unless still open).
    pub recent_days: i64,
    /// How far back the work is read.
    pub plan_days: i64,
    /// The project's slice ID grammar.
    pub grammar: IdGrammar,
    /// The questions file's markers and the owner's words.
    pub locale: Locale,
    /// The project's secondary executors (`[executors.<name>]`, enabled or not): a slice one of them built shows
    /// as an executor's.
    pub executors: Vec<String>,
    /// The owner gates (`[[owner_gates]]`): the slices each covers, for the sign-off asks.
    pub owner_gates: Vec<OwnerGate>,
    /// The word `g` pastes: the locale's first go word, else the first of `[owner] go_words`, else `go`.
    pub go_word: String,
    /// The project's ops dir, where `H` writes the hold (empty outside a project).
    pub ops_dir: PathBuf,
    /// The agent markers in the cockpit's own environment: any of them turns the owner keys off (architecture §14).
    pub agent_markers: Vec<String>,
    /// A line for the status bar at start: the old config file read as a fallback.
    pub notice: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self::build(&ProjectConfig::default(), "", PathBuf::new(), &UserConfig::default())
    }
}

impl Config {
    /// The settings of a context's project.
    pub fn from_ctx(ctx: &Ctx) -> Self {
        let mut c = match &ctx.project {
            Some(p) => {
                let mut c = Self::build(&p.config, &p.id, p.main_root.clone(), &ctx.user);
                c.ops_dir = p.ops_dir.clone();
                c
            }
            None => Self::build(&ProjectConfig::default(), "", ctx.cwd.clone(), &ctx.user),
        };
        c.agent_markers = ctx.env.agent_markers.clone();
        c
    }

    /// The settings of project `id` (its `caster.toml` is `cfg`, its main checkout `repo`) on this machine.
    pub fn build(cfg: &ProjectConfig, id: &str, repo: PathBuf, user: &UserConfig) -> Self {
        let name = cfg.project.name.trim();
        let orchestrator = user
            .projects
            .get(id)
            .map(|p| p.orchestrator.trim().to_string())
            .filter(|o| !o.is_empty())
            .unwrap_or_else(|| "auto".into());
        let share = user.budget.get("claude").map_or(0.0, |b| b.window_share_of_week);
        Self {
            project: if name.is_empty() {
                id.to_string()
            } else {
                name.to_string()
            },
            milestone: cfg.project.milestone.trim().to_string(),
            areas: cfg.areas.clone(),
            orchestrator,
            repo,
            window_budget: (share > 0.0).then_some(share * 100.0),
            recent_days: i64::from(user.cockpit.recent_days),
            plan_days: i64::from(user.cockpit.plan_days),
            grammar: IdGrammar::from_cfg(&cfg.ids).unwrap_or_default(),
            locale: caster_core::locale::resolve(cfg),
            executors: cfg.executors.keys().cloned().collect(),
            owner_gates: cfg.owner_gates.clone(),
            go_word: go_word(cfg),
            ops_dir: PathBuf::new(),
            agent_markers: Vec::new(),
            notice: None,
        }
    }

    /// Why the owner keys are off here, when they are: agent markers in the cockpit's own environment.
    pub fn owner_refusal(&self) -> Option<String> {
        (!self.agent_markers.is_empty()).then(|| {
            format!(
                "owner keys are off: this terminal carries agent markers ({}); run the cockpit in your own terminal",
                self.agent_markers.join(", ")
            )
        })
    }

    /// The oldest work still read: slices pushed before it drop out of the counts and the map.
    pub fn plan_horizon(&self, now: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Utc> {
        now - chrono::Duration::days(self.plan_days.max(self.recent_days))
    }

    /// The main checkout, or the current directory when it is not known.
    pub fn repo(&self) -> PathBuf {
        if self.repo.as_os_str().is_empty() {
            std::env::current_dir().unwrap_or_default()
        } else {
            self.repo.clone()
        }
    }
}

/// How the cockpit finds its project: `-C <dir>`, `--project <id>` (an entry of the user config's `[projects]`),
/// or the current directory; outside a project, the one project the user config lists.
#[derive(Debug, Clone, Default)]
pub struct Target {
    pub dir: Option<PathBuf>,
    pub project: Option<String>,
    /// `--user-config <file>`: the user config file.
    pub user_config: Option<PathBuf>,
}

/// The word `g` pastes: the locale's first go word, else the first of `[owner] go_words`, else `go`.
fn go_word(cfg: &ProjectConfig) -> String {
    let loc = caster_core::locale::resolve(cfg);
    loc.go
        .iter()
        .chain(&cfg.owner.go_words)
        .map(|w| w.trim())
        .find(|w| !w.is_empty())
        .unwrap_or("go")
        .to_string()
}

/// The old config file the cockpit falls back on: `old` when it exists and no user config file does.
pub fn legacy_in_use(ctx: &Ctx, old: Option<&Path>) -> Option<PathBuf> {
    if ctx.user_file.is_some() {
        return None;
    }
    old.filter(|p| p.is_file()).map(Path::to_path_buf)
}

/// The line the cockpit shows while it reads the old config file at its default place as the fallback.
pub fn legacy_notice(ctx: &Ctx) -> Option<String> {
    legacy_in_use(ctx, crate::legacy::default_path().as_deref()).map(|p| {
        format!(
            "reading the old config {} (no user config yet): `caster cockpit --migrate-config` converts it",
            p.display()
        )
    })
}

/// The context of the target's project; an error when no project is found.
pub fn context(t: &Target) -> anyhow::Result<Ctx> {
    context_with(t, crate::legacy::default_path().as_deref())
}

/// [`context`] with the old config file at `old`: while no user config exists, its machine facts fill the user
/// config and its repository is where the project is looked for when nothing else names one.
pub fn context_with(t: &Target, old: Option<&Path>) -> anyhow::Result<Ctx> {
    let mut opts = GlobalOpts::default();
    opts.project = t.dir.clone();
    opts.config = t.user_config.clone();
    let ctx = caster::context(&opts).map_err(|e| anyhow!("{}", e.message))?;
    let fallback = match legacy_in_use(&ctx, old) {
        Some(p) => crate::legacy::OldConfig::load(&p)?,
        None => None,
    };
    let repo = match &t.project {
        Some(id) => Some(project_repo(&ctx.user, id)?),
        None if ctx.project.is_none() && ctx.project_error.is_none() && t.dir.is_none() => {
            sole_repo(&ctx.user).or_else(|| fallback.as_ref().and_then(|f| f.repo_path()))
        }
        None => None,
    };
    let mut ctx = match repo {
        Some(r) => {
            opts.project = Some(r);
            caster::context(&opts).map_err(|e| anyhow!("{}", e.message))?
        }
        None => ctx,
    };
    if let Some(f) = &fallback {
        let id = ctx.project.as_ref().map(|p| p.id.clone());
        f.overlay(&mut ctx.user, id.as_deref());
        ctx.claude_home = Some(caster_claude::ClaudeHome::locate(&ctx.user, &ctx.env).root);
    }
    if ctx.project.is_none() {
        if let Some(e) = &ctx.project_error {
            bail!("{}", e.message);
        }
        bail!(
            "not inside a caster project: run from the repository, pass -C <dir>, or --project <id> for a project the \
             user config lists"
        );
    }
    Ok(ctx)
}

/// The repository the user config records for project `id`.
fn project_repo(user: &UserConfig, id: &str) -> anyhow::Result<PathBuf> {
    let p = user
        .projects
        .get(id)
        .with_context(|| format!("the user config lists no project {id:?}"))?;
    let repo = p.repo.trim();
    if repo.is_empty() {
        bail!("the user config has no repo for project {id:?}");
    }
    Ok(caster_op::expand_home(repo, dirs::home_dir().as_deref()).unwrap_or_else(|| PathBuf::from(repo)))
}

/// The repository of the only project the user config lists, when it lists exactly one with a repo.
fn sole_repo(user: &UserConfig) -> Option<PathBuf> {
    let mut it = user.projects.values().map(|p| p.repo.trim()).filter(|r| !r.is_empty());
    match (it.next(), it.next()) {
        (Some(r), None) => {
            Some(caster_op::expand_home(r, dirs::home_dir().as_deref()).unwrap_or_else(|| PathBuf::from(r)))
        }
        _ => None,
    }
}

/// A context factory for the collectors: the context of `first`'s project, rebuilt from the config files at most
/// every [`CTX_TTL`] (a build that fails keeps the last good one).
pub fn factory(t: Target, first: Ctx) -> CtxFactory {
    let dir = first.project.as_ref().map(|p| p.root.clone());
    let target = Target {
        dir: dir.or(t.dir),
        project: None,
        user_config: t.user_config,
    };
    let cache: Mutex<(Instant, Ctx)> = Mutex::new((Instant::now(), first));
    Arc::new(move || {
        let mut c = cache.lock().map_err(|_| poisoned())?;
        if c.0.elapsed() >= CTX_TTL
            && let Ok(fresh) = context(&target)
        {
            *c = (Instant::now(), fresh);
        }
        Ok(c.1.clone())
    })
}

fn poisoned() -> caster_contracts::CasterError {
    caster_contracts::CasterError::new(caster_contracts::ErrorCode::Internal, "the context cache is poisoned")
}

/// Where the settings come from, and the keys the cockpit reads (`--config`).
pub fn describe(ctx: &Ctx) -> String {
    let shown = |p: Option<&Path>| p.map_or_else(|| "(none: defaults)".to_string(), |p| p.display().to_string());
    let project_file = ctx.project.as_ref().map(|p| p.root.join("caster.toml"));
    let old = legacy_in_use(ctx, crate::legacy::default_path().as_deref())
        .map(|p| format!("old config:     {} (read while no user config exists)\n", p.display()))
        .unwrap_or_default();
    format!(
        "project config: {}\nuser config:    {}\n{old}\n# caster.toml\n{PROJECT_TEMPLATE}\n# user config\n{USER_TEMPLATE}",
        shown(project_file.as_deref()),
        shown(ctx.user_file.as_deref()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The legacy fixture (architecture §14): the origin project's settings, scrubbed, with the pt-BR locale.
    const ORIGIN: &str = include_str!("../../../fixtures/legacy/origin.caster.toml");

    #[test]
    fn template_parses_to_the_defaults() {
        let user: UserConfig = toml::from_str(USER_TEMPLATE).unwrap();
        let project: ProjectConfig = toml::from_str(PROJECT_TEMPLATE).unwrap();
        let c = Config::build(&project, "", PathBuf::new(), &user);
        let d = Config::default();
        assert_eq!(c.project, d.project);
        assert_eq!(c.milestone, d.milestone);
        assert_eq!(c.areas, d.areas);
        assert_eq!(c.orchestrator, d.orchestrator);
        assert_eq!(c.window_budget, d.window_budget);
        assert_eq!(c.recent_days, d.recent_days);
        assert_eq!(c.plan_days, d.plan_days);
        assert_eq!(c.locale, d.locale);
        assert_eq!(c.go_word, "go");
        assert_eq!(user, UserConfig::default(), "the user template is the defaults");
        assert_eq!(d.orchestrator, "auto");
        assert_eq!(d.window_budget, None, "uncalibrated by default");
        assert_eq!(d.areas.len(), 1, "one area takes every slice");

        // The legacy fixture is a complete caster.toml: it loads and validates, and what the cockpit reads from it
        // is the origin's, not a default.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("caster.toml"), ORIGIN).unwrap();
        let origin = caster_core::config::Project::load(&dir.path().join("caster.toml")).expect("the fixture loads");
        let errors: Vec<_> = caster_core::config::validate(&origin.cfg)
            .into_iter()
            .filter(|f| f.level == caster_contracts::config::FindingLevel::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
        let c = Config::build(&origin.cfg, &origin.cfg.project.id, PathBuf::from("/src/origin"), &user);
        assert_eq!(c.locale.tag, "pt-BR");
        assert_eq!(c.locale.answer, "Resposta");
        assert_eq!(
            c.go_word, "go",
            "the locale's first go word; pt-BR keeps the English one"
        );
        assert_eq!((c.project.as_str(), c.milestone.as_str()), ("origin", "alpha 0.1"));
        assert_eq!(c.areas.len(), 6);
        assert_eq!(c.executors, ["kimi"]);
        assert!(c.grammar.is_id("G28-E6B") && c.grammar.is_id("D1"));
        assert_eq!(
            c.grammar
                .parse("G30-W5")
                .map(|x| caster_core::ids::short(&x).to_string())
                .as_deref(),
            Some("W5")
        );
    }

    #[test]
    fn partial_config_keeps_defaults() {
        // The fixture sets the project's facts and nothing of the user's: every user key keeps its default.
        let origin: ProjectConfig = toml::from_str(ORIGIN).unwrap();
        let user = UserConfig::default();
        let c = Config::build(&origin, "origin", PathBuf::from("/src/origin"), &user);
        let d = Config::default();
        assert_eq!(c.recent_days, d.recent_days);
        assert_eq!(c.plan_days, d.plan_days);
        assert_eq!(c.window_budget, None);
        assert_eq!(c.orchestrator, "auto");
        assert_eq!(c.repo(), PathBuf::from("/src/origin"));
        assert!(origin.ids.legacy_studies && origin.commits.legacy_direct);
        assert_eq!(origin.paths.questions, "@ops/perguntas_marco1.md");
        assert_eq!(
            origin.review,
            ProjectConfig::default().review,
            "what it leaves out is the default"
        );

        // The user config's keys, partly set, over the same project.
        let user: UserConfig = toml::from_str(
            "[cockpit]\nrecent_days = 7\n\n[budget.claude]\nwindow_share_of_week = 0.17\n\n[projects.origin]\n\
             orchestrator = \"lead\"\n",
        )
        .unwrap();
        let c = Config::build(&origin, "origin", PathBuf::from("/src/origin"), &user);
        assert_eq!(c.recent_days, 7);
        assert_eq!(c.plan_days, d.plan_days);
        assert_eq!(user.cockpit.refresh_secs, UserConfig::default().cockpit.refresh_secs);
        assert_eq!(c.orchestrator, "lead");
        assert!((c.window_budget.unwrap() - 17.0).abs() < 1e-9);
        let mut no_name = origin.clone();
        no_name.project.name.clear();
        assert_eq!(
            Config::build(&no_name, "origin", PathBuf::new(), &user).project,
            "origin",
            "the ID stands in for an empty name"
        );
    }

    #[test]
    fn cockpit_owner_keys_need_a_clean_environment() {
        let mut c = Config::default();
        assert_eq!(c.owner_refusal(), None);
        c.agent_markers = vec!["CLAUDECODE".into(), "CASTER_AGENT_SHELL".into()];
        let r = c.owner_refusal().expect("refused under agent markers");
        assert!(r.contains("CLAUDECODE, CASTER_AGENT_SHELL"), "{r}");
        let mut p = ProjectConfig::default();
        p.project.owner_language = "custom".into();
        p.owner.go_words = vec![" ".into(), "proceed".into()];
        assert_eq!(go_word(&p), "go", "custom keeps the en words");
    }
}
