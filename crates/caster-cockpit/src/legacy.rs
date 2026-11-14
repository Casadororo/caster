//! The cockpit's old config file, `<config_dir>/cockpit/config.toml` (`%APPDATA%\cockpit\config.toml` on Windows;
//! architecture §14). It held machine paths and project settings in one flat file. caster splits them: machine facts
//! go to the user config (`<config_dir>/caster/config.toml`), project facts to the repository's `caster.toml`.
//!
//! - While no user config exists, the old file is read as a fallback for one release: its machine facts
//!   ([`OldConfig::overlay`]) and its repository, to find the project from anywhere.
//! - `caster cockpit --migrate-config` ([`migrate`]) adds its machine facts to the user config (only tables the
//!   user config lacks; a key the user config already sets is kept and reported) and prints the project keys to add
//!   to `caster.toml`.
//!
//! Only keys present in the old file move: the old built-in defaults are not carried over.

use anyhow::{Context as _, bail};
use caster_contracts::config::{Area, ProjectConfig, UserConfig};
use caster_op::{Capability, Ctx};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// The old file, when the platform has a config directory.
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("cockpit").join("config.toml"))
}

/// The keys of the old file. Every key is optional; `None` is a key the file leaves out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OldConfig {
    pub project: Option<String>,
    pub claude_home: Option<String>,
    pub orchestrator: Option<String>,
    /// The share of the weekly limit one 5 h window may use, in percent.
    pub window_budget: Option<f64>,
    pub repo: Option<String>,
    pub integration_branch: Option<String>,
    pub integration_worktree: Option<String>,
    /// The orchestrator's ops folder, which held the questions file.
    pub ops_dir: Option<String>,
    pub questions_file: Option<String>,
    /// The executor's separate clone and its isolated home.
    pub kimi_clone: Option<String>,
    pub kimi_home: Option<String>,
    pub recent_days: Option<i64>,
    pub refresh_secs: Option<i64>,
    pub quota_secs: Option<i64>,
    pub milestone: Option<String>,
    pub plan_days: Option<i64>,
    pub areas: Option<Vec<Area>>,
    /// Keys the old format did not have, reported and skipped.
    pub unknown: Vec<String>,
}

/// The executor the old file's clone and home belonged to.
const OLD_EXECUTOR: &str = "kimi";

impl OldConfig {
    /// Parses the old file's text.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let t: Table = text.parse().context("the old cockpit config is not valid TOML")?;
        let mut c = Self::default();
        let s = |k: &str| -> anyhow::Result<Option<String>> {
            match t.get(k) {
                None => Ok(None),
                Some(Value::String(v)) => Ok(Some(v.trim().to_string()).filter(|v| !v.is_empty())),
                Some(_) => bail!("{k} in the old cockpit config must be a string"),
            }
        };
        let int = |k: &str| -> anyhow::Result<Option<i64>> {
            match t.get(k) {
                None => Ok(None),
                Some(Value::Integer(v)) => Ok(Some(*v)),
                Some(_) => bail!("{k} in the old cockpit config must be a whole number"),
            }
        };
        c.project = s("project")?;
        c.claude_home = s("claude_home")?;
        c.orchestrator = s("orchestrator")?;
        c.window_budget = match t.get("window_budget") {
            None => None,
            Some(Value::Float(v)) => Some(*v),
            Some(Value::Integer(v)) => Some(*v as f64),
            Some(_) => bail!("window_budget in the old cockpit config must be a number"),
        };
        c.repo = s("repo")?;
        c.integration_branch = s("integration_branch")?;
        c.integration_worktree = s("integration_worktree")?;
        c.ops_dir = s("ops_dir")?;
        c.questions_file = s("questions_file")?;
        c.kimi_clone = s("kimi_clone")?;
        c.kimi_home = s("kimi_home")?;
        c.recent_days = int("recent_days")?;
        c.refresh_secs = int("refresh_secs")?;
        c.quota_secs = int("quota_secs")?;
        c.milestone = s("milestone")?;
        c.plan_days = int("plan_days")?;
        c.areas = match t.get("areas") {
            None => None,
            Some(Value::Array(items)) => Some(items.iter().map(area).collect::<anyhow::Result<_>>()?),
            Some(_) => bail!("areas in the old cockpit config must be an array of tables"),
        };
        const KNOWN: &[&str] = &[
            "project",
            "claude_home",
            "orchestrator",
            "window_budget",
            "repo",
            "integration_branch",
            "integration_worktree",
            "ops_dir",
            "questions_file",
            "kimi_clone",
            "kimi_home",
            "recent_days",
            "refresh_secs",
            "quota_secs",
            "milestone",
            "plan_days",
            "areas",
        ];
        c.unknown = t.keys().filter(|k| !KNOWN.contains(&k.as_str())).cloned().collect();
        Ok(c)
    }

    /// The old file at `path`; `None` when there is none.
    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text)
                .with_context(|| format!("{}", path.display()))
                .map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// The repository the old file names, with `~` expanded.
    pub fn repo_path(&self) -> Option<PathBuf> {
        let r = self.repo.as_deref()?;
        Some(caster_op::expand_home(r, dirs::home_dir().as_deref()).unwrap_or_else(|| PathBuf::from(r)))
    }

    /// The fallback: the old file's machine facts on a user config that has no file of its own. `project` is the
    /// project's ID, when it is known, for its `[projects.<id>]` entry.
    pub fn overlay(&self, user: &mut UserConfig, project: Option<&str>) {
        if let Some(h) = &self.claude_home {
            user.claude.home = h.clone();
        }
        if let Some(n) = self.refresh_secs {
            user.cockpit.refresh_secs = n.clamp(1, 3600) as u64;
        }
        if let Some(n) = self.recent_days {
            user.cockpit.recent_days = n.clamp(0, 3650) as u32;
        }
        if let Some(n) = self.plan_days {
            user.cockpit.plan_days = n.clamp(0, 36500) as u32;
        }
        if let Some(n) = self.quota_secs {
            user.quota.refresh_secs = n.clamp(1, 86_400) as u64;
        }
        if let Some(share) = self.share() {
            user.budget.entry("claude".into()).or_default().window_share_of_week = share;
        }
        if let Some(id) = project.filter(|id| !id.is_empty()) {
            let entry = user.projects.entry(id.to_string()).or_default();
            if entry.repo.trim().is_empty()
                && let Some(r) = &self.repo
            {
                entry.repo = r.clone();
            }
            if let Some(o) = &self.orchestrator
                && matches!(entry.orchestrator.trim(), "" | "auto")
            {
                entry.orchestrator = o.clone();
            }
        }
    }

    /// `window_budget` as the user config's share of the week (17.0 -> 0.17).
    fn share(&self) -> Option<f64> {
        self.window_budget
            .filter(|w| w.is_finite() && *w > 0.0)
            .map(|w| (w / 100.0 * 10_000.0).round() / 10_000.0)
    }

    /// The user-config tables the old file's machine facts become.
    pub fn user_blocks(&self, id: &str) -> Vec<Block> {
        let mut out = Vec::new();
        let str_v = |s: &str| Value::String(s.to_string());
        if let Some(h) = self
            .claude_home
            .as_deref()
            .filter(|h| !caster_claude::ClaudeHome::is_default(h))
        {
            out.push(Block::table(&["claude"]).key("home", str_v(h), None));
        }
        if self.repo.is_some() || self.orchestrator.is_some() {
            let mut b = Block::table(&["projects", id]);
            if let Some(r) = &self.repo {
                b = b.key("repo", str_v(r), None);
            }
            if let Some(o) = &self.orchestrator {
                b = b.key("orchestrator", str_v(o), None);
            }
            out.push(b);
        }
        if self.kimi_clone.is_some() || self.kimi_home.is_some() {
            let mut b = Block::array("executors")
                .key("name", str_v(OLD_EXECUTOR), None)
                .key("kind", str_v(OLD_EXECUTOR), None)
                .key("project", str_v(id), None);
            if let Some(c) = &self.kimi_clone {
                b = b.key(
                    "clone",
                    str_v(c),
                    Some("a separate clone; never a worktree of the primary"),
                );
            }
            if let Some(h) = &self.kimi_home {
                b = b.key("home", str_v(h), Some("its isolated vendor home"));
            }
            out.push(b.key("cli", str_v(OLD_EXECUTOR), None));
        }
        if let Some(share) = self.share() {
            out.push(Block::table(&["budget", "claude"]).key(
                "window_share_of_week",
                Value::Float(share),
                Some("from window_budget"),
            ));
        }
        if let Some(n) = self.quota_secs {
            out.push(Block::table(&["quota"]).key("refresh_secs", Value::Integer(n), Some("from quota_secs")));
        }
        let mut cockpit = Block::table(&["cockpit"]);
        for (k, v) in [
            ("refresh_secs", self.refresh_secs),
            ("recent_days", self.recent_days),
            ("plan_days", self.plan_days),
        ] {
            if let Some(n) = v {
                cockpit = cockpit.key(k, Value::Integer(n), None);
            }
        }
        if !cockpit.keys.is_empty() {
            out.push(cockpit);
        }
        out
    }

    /// The `caster.toml` tables the old file's project facts become.
    pub fn project_blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        let str_v = |s: &str| Value::String(s.to_string());
        let mut project = Block::table(&["project"]);
        if let Some(p) = &self.project {
            project = project.key("name", str_v(p), None);
        }
        if let Some(m) = &self.milestone {
            project = project.key("milestone", str_v(m), None);
        }
        project = project.key(
            "owner_language",
            str_v("legacy"),
            Some("the old cockpit's questions layout (pt-BR words, `(padrão: …)`)"),
        );
        out.push(project);
        let mut git = Block::table(&["git"]);
        if let Some(b) = &self.integration_branch {
            git = git.key("integration_branch", str_v(b), None);
        }
        if let Some(w) = &self.integration_worktree {
            git = git.key("integration_worktree", str_v(w), None);
        }
        if !git.keys.is_empty() {
            out.push(git);
        }
        if let Some(q) = &self.questions_file {
            out.push(Block::table(&["paths"]).key(
                "questions",
                str_v(&format!("@ops/{q}")),
                Some("the file moves into the project's ops dir"),
            ));
        }
        if self.kimi_clone.is_some() || self.kimi_home.is_some() {
            out.push(Block::table(&["executors", OLD_EXECUTOR]).key("enabled", Value::Boolean(true), None));
        }
        for a in self.areas.iter().flatten() {
            let groups = Value::Array(a.groups.iter().map(|g| str_v(g)).collect());
            out.push(
                Block::array("areas")
                    .key("name", str_v(&a.name), None)
                    .key("groups", groups, None),
            );
        }
        out
    }
}

fn area(v: &Value) -> anyhow::Result<Area> {
    let t = v.as_table().context("each [[areas]] entry is a table")?;
    let mut a = Area::default();
    a.name = t
        .get("name")
        .and_then(Value::as_str)
        .context("each [[areas]] entry needs a name")?
        .to_string();
    a.groups = match t.get("groups") {
        None => Vec::new(),
        Some(Value::Array(g)) => g
            .iter()
            .map(|x| x.as_str().map(str::to_string).context("areas groups are strings"))
            .collect::<anyhow::Result<_>>()?,
        Some(_) => bail!("areas groups must be an array of strings"),
    };
    Ok(a)
}

/// One TOML table to write or print: `[a.b]` or `[[a]]`, with its keys in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub path: Vec<String>,
    /// An entry of an array of tables (`[[path]]`).
    pub array: bool,
    pub keys: Vec<(String, Value, Option<String>)>,
}

impl Block {
    fn table(path: &[&str]) -> Self {
        Self {
            path: path.iter().map(|p| (*p).to_string()).collect(),
            array: false,
            keys: Vec::new(),
        }
    }

    fn array(name: &str) -> Self {
        Self {
            path: vec![name.to_string()],
            array: true,
            keys: Vec::new(),
        }
    }

    fn key(mut self, k: &str, v: Value, comment: Option<&str>) -> Self {
        self.keys.push((k.to_string(), v, comment.map(str::to_string)));
        self
    }

    /// `[a.b]` or `[[a]]`, each path part quoted when it is not a bare key.
    pub fn header(&self) -> String {
        let parts: Vec<String> = self.path.iter().map(|p| key_text(p)).collect();
        if self.array {
            format!("[[{}]]", parts.join("."))
        } else {
            format!("[{}]", parts.join("."))
        }
    }

    /// The table as TOML text: the header, then `key = value  # comment` lines.
    pub fn render(&self, keys: &[&(String, Value, Option<String>)]) -> String {
        let mut s = format!("{}\n", self.header());
        for (k, v, c) in keys {
            let line = format!("{} = {}", key_text(k), v);
            match c {
                Some(c) => s.push_str(&format!("{line:<40} # {c}\n")),
                None => s.push_str(&format!("{line}\n")),
            }
        }
        s
    }

    fn render_all(&self) -> String {
        self.render(&self.keys.iter().collect::<Vec<_>>())
    }
}

/// A key as TOML writes it: bare when it can be, quoted otherwise.
fn key_text(k: &str) -> String {
    if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        k.to_string()
    } else {
        Value::String(k.to_string()).to_string()
    }
}

/// The value at a dotted path of a table.
fn get<'a>(t: &'a Table, path: &[String]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let v = t.get(first)?;
    if rest.is_empty() {
        Some(v)
    } else {
        get(v.as_table()?, rest)
    }
}

/// Whether two values say the same (a float and an integer of equal value do).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Integer(y)) | (Value::Integer(y), Value::Float(x)) => (*x - *y as f64).abs() < 1e-9,
        (Value::Float(x), Value::Float(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

/// What a migration does to one config text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Merge {
    /// The text to write: the old text with the new tables appended (unchanged when nothing is added).
    pub text: String,
    /// The tables added, as written.
    pub added: Vec<String>,
    /// Keys the config already sets to another value: kept, with the old file's value (`key: yours, old`).
    pub kept: Vec<String>,
    /// Keys a table the config already has lacks: to add by hand under that table.
    pub by_hand: Vec<String>,
    /// Keys left out because this caster's user-config check refuses them (`CFG002`), with its message.
    pub refused: Vec<String>,
}

/// [`merge_text`], then the user-config check of caster-core: a key it refuses as out of scope (`CFG002`) is left out
/// and reported, so the written file always loads; any other error refuses the whole merge.
pub fn merge_checked(existing: &str, blocks: &[Block]) -> anyhow::Result<Merge> {
    let mut blocks = blocks.to_vec();
    let mut refused = Vec::new();
    for _ in 0..8 {
        let mut m = merge_text(existing, &blocks)?;
        let errors: Vec<_> = caster_core::config::lint_user(&m.text)
            .into_iter()
            .filter(|f| f.level == caster_contracts::config::FindingLevel::Error)
            .collect();
        if errors.is_empty() {
            m.refused = refused;
            return Ok(m);
        }
        let mut dropped = false;
        for f in &errors {
            if f.id != "CFG002" {
                continue;
            }
            for b in blocks.iter_mut().filter(|b| !b.array) {
                let before = b.keys.len();
                let path = b.path.join(".");
                b.keys.retain(|(k, _, _)| format!("{path}.{k}") != f.key);
                if b.keys.len() < before {
                    refused.push(format!("{}: {}", f.key, f.message));
                    dropped = true;
                }
            }
        }
        blocks.retain(|b| !b.keys.is_empty());
        if !dropped {
            let list: Vec<String> = errors
                .iter()
                .map(|f| format!("{} {}: {}", f.id, f.key, f.message))
                .collect();
            bail!(
                "the merged user config would not load, so nothing was written:\n  {}",
                list.join("\n  ")
            );
        }
    }
    bail!("the merged user config would not load, so nothing was written")
}

/// Merges `blocks` into a config text without rewriting it: a table it lacks is appended whole; in a table it has,
/// a key it sets is kept and a key it lacks is reported for adding by hand. An `[[array]]` entry whose `name` the
/// text already has is skipped.
pub fn merge_text(existing: &str, blocks: &[Block]) -> anyhow::Result<Merge> {
    let table: Table = if existing.trim().is_empty() {
        Table::new()
    } else {
        existing.parse().context("the config file is not valid TOML")?
    };
    let mut m = Merge {
        text: existing.to_string(),
        ..Merge::default()
    };
    let mut appended = String::new();
    for b in blocks {
        if b.array {
            let name = b.keys.iter().find(|(k, _, _)| k == "name").map(|(_, v, _)| v);
            let present = get(&table, &b.path).and_then(Value::as_array).is_some_and(|items| {
                items
                    .iter()
                    .any(|i| name.is_some_and(|n| i.get("name").is_some_and(|x| same(x, n))))
            });
            if !present {
                let text = b.render_all();
                appended.push_str(&format!("\n{text}"));
                m.added.push(text);
            }
            continue;
        }
        match get(&table, &b.path) {
            None => {
                let text = b.render_all();
                appended.push_str(&format!("\n{text}"));
                m.added.push(text);
            }
            Some(Value::Table(t)) => {
                for (k, v, _) in &b.keys {
                    match t.get(k) {
                        Some(x) if same(x, v) => {}
                        Some(x) => m
                            .kept
                            .push(format!("{}.{k}: yours {x}, the old file's {v}", b.path.join("."))),
                        None => m.by_hand.push(format!("{} {k} = {v}", b.header())),
                    }
                }
            }
            Some(_) => m.by_hand.push(format!(
                "{} (the config has {} as a value, not a table)",
                b.header(),
                b.path.join(".")
            )),
        }
    }
    if !appended.is_empty() {
        if !m.text.is_empty() && !m.text.ends_with('\n') {
            m.text.push('\n');
        }
        if m.text.is_empty() {
            m.text
                .push_str("# caster user config (architecture §4.2): machine facts only, never secrets.\nschema = 1\n");
        }
        m.text.push_str(&appended);
    }
    Ok(m)
}

/// The project keys still to add to a project config: the blocks with the keys it already sets to the same value
/// left out (and the tables left empty dropped). With no config, every block.
pub fn project_keys_missing(cfg: Option<&ProjectConfig>, blocks: &[Block]) -> (String, Vec<String>) {
    let table: Option<Table> = cfg.and_then(|c| Table::try_from(c).ok());
    let mut text = String::new();
    let mut already = Vec::new();
    let mut areas_done = false;
    for b in blocks {
        if b.array {
            // The areas move as a whole list: printed unless the config's list is the same.
            if b.path == ["areas"] {
                if areas_done {
                    continue;
                }
                areas_done = true;
                let wanted: Vec<&Block> = blocks.iter().filter(|x| x.array && x.path == ["areas"]).collect();
                let same_list = table
                    .as_ref()
                    .and_then(|t| t.get("areas"))
                    .and_then(Value::as_array)
                    .is_some_and(|have| {
                        have.len() == wanted.len()
                            && have
                                .iter()
                                .zip(&wanted)
                                .all(|(h, w)| w.keys.iter().all(|(k, v, _)| h.get(k).is_some_and(|x| same(x, v))))
                    });
                if same_list {
                    already.push(format!("[[areas]] ({} areas)", wanted.len()));
                } else {
                    for w in wanted {
                        text.push_str(&w.render_all());
                        text.push('\n');
                    }
                }
                continue;
            }
            text.push_str(&b.render_all());
            text.push('\n');
            continue;
        }
        let keys: Vec<&(String, Value, Option<String>)> = b
            .keys
            .iter()
            .filter(|(k, v, _)| {
                let mut path = b.path.clone();
                path.push(k.clone());
                let has = table.as_ref().and_then(|t| get(t, &path)).is_some_and(|x| same(x, v));
                if has {
                    already.push(format!("{}.{k}", b.path.join(".")));
                }
                !has
            })
            .collect();
        if !keys.is_empty() {
            text.push_str(&b.render(&keys));
            text.push('\n');
        }
    }
    (text.trim_end().to_string(), already)
}

/// `--migrate-config`: the options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrateOpts {
    /// The old file; the default location when `None`.
    pub file: Option<PathBuf>,
    /// Show what would be written, write nothing.
    pub dry_run: bool,
    /// The project ID for `[projects.<id>]` (`--project`).
    pub project: Option<String>,
}

/// Converts the old file: adds its machine facts to the user config (unless `dry_run`) and returns the report,
/// which ends with the project keys to add to `caster.toml`.
pub fn migrate(ctx: &Ctx, o: &MigrateOpts) -> anyhow::Result<String> {
    let path = match o.file.clone().or_else(default_path) {
        Some(p) => p,
        None => bail!("this platform has no config directory: pass the old file, --migrate-config <file>"),
    };
    let Some(old) = OldConfig::load(&path)? else {
        bail!("no old cockpit config at {}", path.display());
    };
    let id = o
        .project
        .clone()
        .or_else(|| ctx.project.as_ref().map(|p| p.id.clone()))
        .or_else(|| old.project.as_deref().map(slug))
        .filter(|id| !id.is_empty())
        .context("no project ID: run from the repository, or pass --project <id>")?;
    let user_path = ctx
        .user_file
        .clone()
        .or_else(|| ctx.opts.config.clone())
        .or_else(caster_core::config::user_config_path)
        .context("this platform has no config directory: pass --user-config <file>")?;
    let existing = match std::fs::read_to_string(&user_path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", user_path.display())),
    };
    let merge = merge_checked(&existing, &old.user_blocks(&id))?;
    let wrote = !merge.added.is_empty() && !o.dry_run;
    if wrote {
        ctx.caps
            .require(Capability::WriteMachine)
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        if let Some(dir) = user_path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        }
        caster_io::fsx::atomic_write(&user_path, merge.text.as_bytes())
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
    }
    let project_cfg = ctx.project.as_ref().map(|p| &p.config);
    let ops = ctx
        .project
        .as_ref()
        .map(|p| p.ops_dir.clone())
        .unwrap_or_else(|| caster_core::config::ops_root(&ctx.user).join(&id));
    Ok(report(
        &path,
        &user_path,
        &old,
        &merge,
        wrote,
        o.dry_run,
        project_cfg,
        ctx,
        &ops,
    ))
}

#[allow(clippy::too_many_arguments)]
fn report(
    old_path: &Path,
    user_path: &Path,
    old: &OldConfig,
    merge: &Merge,
    wrote: bool,
    dry_run: bool,
    project_cfg: Option<&ProjectConfig>,
    ctx: &Ctx,
    ops: &Path,
) -> String {
    let mut o = format!("old cockpit config: {}\n", old_path.display());
    for k in &old.unknown {
        o.push_str(&format!("  skipped: {k} (not a key of the old format)\n"));
    }
    let verb = if wrote {
        "added to"
    } else if dry_run {
        "would add to"
    } else {
        "nothing to add to"
    };
    o.push_str(&format!("\nuser config: {verb} {}\n", user_path.display()));
    if !merge.added.is_empty() {
        for t in &merge.added {
            o.push('\n');
            o.push_str(t);
        }
    }
    for k in &merge.kept {
        o.push_str(&format!("  kept {k}\n"));
    }
    for k in &merge.refused {
        o.push_str(&format!("  not written: {k}\n"));
    }
    if !merge.by_hand.is_empty() {
        o.push_str("\nadd by hand to the user config (the table exists, so it is not rewritten):\n");
        for k in &merge.by_hand {
            o.push_str(&format!("  {k}\n"));
        }
    }
    let (keys, already) = project_keys_missing(project_cfg, &old.project_blocks());
    let file = ctx.project.as_ref().map_or_else(
        || "caster.toml".to_string(),
        |p| p.root.join("caster.toml").display().to_string(),
    );
    if keys.is_empty() {
        o.push_str(&format!("\nproject config: {file} already has every key\n"));
    } else {
        o.push_str(&format!("\nadd to the project config, {file}:\n\n{keys}\n"));
    }
    if !already.is_empty() {
        o.push_str(&format!("  already set: {}\n", already.join(", ")));
    }
    if let (Some(dir), Some(q)) = (&old.ops_dir, &old.questions_file) {
        o.push_str(&format!(
            "\nthe questions file lived in {dir}: move {q} into {} for paths.questions\n",
            ops.display()
        ));
    }
    if wrote {
        o.push_str("\nThe old file is no longer read now that the user config exists; delete it when you like.\n");
    }
    o
}

/// A project ID from a project name: lower case, runs of other characters as `-`.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    s.trim_end_matches('-').chars().take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The legacy fixture (architecture §14): the origin project's settings, scrubbed.
    pub(crate) const ORIGIN: &str = include_str!("../../../fixtures/legacy/origin.caster.toml");

    /// An old cockpit config with generic values.
    const OLD: &str = r#"
project = "Acme API"
claude_home = "~/.claude-work"
orchestrator = "lead"
window_budget = 17.0
repo = "C:/src/acme-api"
integration_branch = "trunk"
integration_worktree = ".claude/worktrees/trunk"
ops_dir = "~/ops/acme"
questions_file = "questions.md"
kimi_clone = "C:/src/acme-exec"
kimi_home = "~/.exec-home"
recent_days = 4
refresh_secs = 2
quota_secs = 600
milestone = "beta"
plan_days = 20
colour = "blue"

[[areas]]
name = "api"
groups = ["G1"]

[[areas]]
name = "rest"
"#;

    #[test]
    fn cockpit_old_config_parses_every_key() {
        let c = OldConfig::parse(OLD).unwrap();
        assert_eq!(c.project.as_deref(), Some("Acme API"));
        assert_eq!(c.window_budget, Some(17.0));
        assert_eq!(c.recent_days, Some(4));
        assert_eq!(c.areas.as_ref().map(Vec::len), Some(2));
        assert_eq!(c.areas.as_ref().unwrap()[1].groups, Vec::<String>::new());
        assert_eq!(c.unknown, ["colour"]);
        assert_eq!(
            OldConfig::parse("").unwrap(),
            OldConfig::default(),
            "every key is optional"
        );
        assert!(OldConfig::parse("recent_days = \"x\"").is_err());
        assert!(OldConfig::parse("not toml =").is_err());
        assert_eq!(slug("Acme API"), "acme-api");
    }

    #[test]
    fn cockpit_old_config_overlays_machine_facts() {
        let c = OldConfig::parse(OLD).unwrap();
        let mut user = UserConfig::default();
        c.overlay(&mut user, Some("acme-api"));
        assert_eq!(user.claude.home, "~/.claude-work");
        assert_eq!(
            (
                user.cockpit.refresh_secs,
                user.cockpit.recent_days,
                user.cockpit.plan_days
            ),
            (2, 4, 20)
        );
        assert_eq!(user.quota.refresh_secs, 600);
        assert!((user.budget["claude"].window_share_of_week - 0.17).abs() < 1e-9);
        assert_eq!(user.projects["acme-api"].repo, "C:/src/acme-api");
        assert_eq!(user.projects["acme-api"].orchestrator, "lead");
        let mut user = UserConfig::default();
        OldConfig::default().overlay(&mut user, None);
        assert_eq!(user, UserConfig::default(), "an empty old file changes nothing");
    }

    #[test]
    fn cockpit_migrate_writes_user_keys_once() {
        let c = OldConfig::parse(OLD).unwrap();
        let blocks = c.user_blocks("acme-api");
        let first = merge_checked("", &blocks).unwrap();
        let user: UserConfig = toml::from_str(&first.text).expect("the written config loads");
        assert_eq!(user.projects["acme-api"].repo, "C:/src/acme-api");
        assert_eq!(user.executors.len(), 1);
        assert_eq!(user.executors[0].clone, "C:/src/acme-exec");
        assert_eq!(user.cockpit.recent_days, 4);
        let findings = caster_core::config::lint_user(&first.text);
        assert!(findings.is_empty(), "{findings:?}\n{}", first.text);
        // A key this caster's user-config check refuses is left out and reported, never written.
        let refused_orchestrator = first
            .refused
            .iter()
            .any(|r| r.starts_with("projects.acme-api.orchestrator"));
        assert_eq!(
            refused_orchestrator,
            user.projects["acme-api"].orchestrator != "lead",
            "written, or reported as refused: {:?}",
            first.refused
        );
        let again = merge_checked(&first.text, &blocks).unwrap();
        assert!(again.added.is_empty() && again.kept.is_empty(), "{again:?}");
        assert_eq!(again.text, first.text, "a second run changes nothing");

        // An existing user config keeps its text and its values.
        let mine = "# mine\nschema = 1\n\n[cockpit]\nrecent_days = 9\n\n[projects.other]\nrepo = \"C:/src/other\"\n";
        let m = merge_checked(mine, &blocks).unwrap();
        assert!(m.text.starts_with(mine), "appended, never rewritten");
        assert!(
            m.kept.iter().any(|k| k.starts_with("cockpit.recent_days: yours 9")),
            "{:?}",
            m.kept
        );
        assert!(
            m.by_hand.iter().any(|k| k == "[cockpit] refresh_secs = 2"),
            "{:?}",
            m.by_hand
        );
        let user: UserConfig = toml::from_str(&m.text).unwrap();
        assert_eq!(user.cockpit.recent_days, 9);
        assert_eq!(user.projects.len(), 2, "a new project entry beside the other");
    }

    #[test]
    fn cockpit_migrate_prints_the_fixture_project_keys() {
        // The old file the origin project had, built from the fixture: migrating it gives back the fixture's keys.
        let origin: ProjectConfig = toml::from_str(ORIGIN).unwrap();
        let mut old = String::new();
        old.push_str(&format!("project = {}\n", Value::String(origin.project.name.clone())));
        old.push_str(&format!(
            "milestone = {}\n",
            Value::String(origin.project.milestone.clone())
        ));
        old.push_str(&format!(
            "integration_branch = {}\n",
            Value::String(origin.git.integration_branch.clone())
        ));
        old.push_str(&format!(
            "integration_worktree = {}\n",
            Value::String(origin.git.integration_worktree.clone())
        ));
        let questions = origin.paths.questions.strip_prefix("@ops/").unwrap();
        old.push_str(&format!(
            "questions_file = {}\nkimi_home = \"~/.exec\"\n",
            Value::String(questions.into())
        ));
        for a in &origin.areas {
            let groups: Vec<Value> = a.groups.iter().map(|g| Value::String(g.clone())).collect();
            old.push_str(&format!(
                "\n[[areas]]\nname = {}\ngroups = {}\n",
                Value::String(a.name.clone()),
                Value::Array(groups)
            ));
        }
        let c = OldConfig::parse(&old).unwrap();
        let (keys, already) = project_keys_missing(Some(&origin), &c.project_blocks());
        assert!(keys.contains("owner_language = \"legacy\""), "{keys}");
        assert!(!keys.contains("integration_branch"), "{keys}");
        assert!(!keys.contains("[[areas]]"), "the fixture has the same areas: {keys}");
        assert!(already.iter().any(|k| k == "project.milestone"), "{already:?}");
        assert!(already.iter().any(|k| k.starts_with("[[areas]]")), "{already:?}");
        let (all, none) = project_keys_missing(None, &c.project_blocks());
        assert!(none.is_empty());
        let printed: ProjectConfig = toml::from_str(&format!("{all}\n")).expect("the printed keys are TOML");
        assert_eq!(printed.areas, origin.areas);
        assert_eq!(printed.paths.questions, origin.paths.questions);
        assert!(printed.executors.get("kimi").is_some_and(|e| e.enabled));
    }
}
