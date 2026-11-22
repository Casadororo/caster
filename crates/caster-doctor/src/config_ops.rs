//! The bodies of the `config` ops (architecture §4, §8.2): show, get, validate, paths, explain and migrate.

use crate::site;
use caster_contracts::adopt::TxnPlan;
use caster_contracts::config::{
    CONFIG_SCHEMA, ConfigFile, ConfigFinding, FindingLevel, KeyDoc, ProjectConfig, UserConfig,
};
use caster_contracts::meta::{ConfigGet, ConfigMigrate, ConfigPaths, ConfigShow, ConfigValidate};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::PROJECT_FILE;
use caster_io::fsx::{Txn, WriteMode};
use caster_op::Ctx;
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A file's text, or `CONFIG_INVALID` / `IO`.
fn read_text(p: &Path) -> Result<String, CasterError> {
    let bytes = std::fs::read(p)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", p.display(), e.kind())))?;
    String::from_utf8(bytes)
        .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, format!("{}: not UTF-8 text", p.display())))
}

/// The project config to show: the loaded one, or the load error of an invalid one; `None` outside a project.
fn loaded_project(ctx: &Ctx) -> Result<Option<&ProjectConfig>, CasterError> {
    match (&ctx.project, &ctx.project_error) {
        (Some(p), _) => Ok(Some(&p.config)),
        (None, Some(e)) => Err(e.clone()),
        (None, None) => Ok(None),
    }
}

/// `config show [--effective]`: the files as written (with serde defaults for absent keys), or the effective
/// values (preset defaults applied).
pub(crate) fn show(ctx: &Ctx, effective: bool) -> Result<ConfigShow, CasterError> {
    let file = site::project_file(ctx);
    let user_file = ctx.user_file.clone();
    let mut out = ConfigShow::default();
    out.effective = effective;
    out.project_file = file.as_ref().map(|p| site::shown(p));
    out.user_file = user_file.as_ref().map(|p| site::shown(p));
    if effective {
        out.project = loaded_project(ctx)?.cloned();
        out.user = ctx.user.clone();
    } else {
        loaded_project(ctx)?;
        out.project = match &file {
            Some(f) => Some(toml::from_str::<ProjectConfig>(&read_text(f)?).map_err(|e| {
                CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!("{PROJECT_FILE}: {}", e.message().trim()),
                )
                .with_run("caster config validate")
            })?),
            None => None,
        };
        out.user = match &user_file {
            Some(f) if f.is_file() => toml::from_str::<UserConfig>(&read_text(f)?).map_err(|e| {
                CasterError::new(ErrorCode::ConfigInvalid, format!("user config: {}", e.message().trim()))
                    .with_run("caster config validate")
            })?,
            _ => UserConfig::default(),
        };
    }
    Ok(out)
}

/// One step of a dotted key: a table key or an array index.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Key(String),
    Index(usize),
}

/// `owner_gates[0].name` as `owner_gates`, `0`, `name`. `None` for a malformed key.
fn segments(key: &str) -> Option<Vec<Seg>> {
    let mut out = Vec::new();
    for part in key.trim().split('.') {
        let (name, mut rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if name.is_empty() {
            return None;
        }
        out.push(Seg::Key(name.to_string()));
        while let Some(r) = rest.strip_prefix('[') {
            let close = r.find(']')?;
            out.push(Seg::Index(r[..close].parse().ok()?));
            rest = &r[close + 1..];
        }
        if !rest.is_empty() {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn walk_json<'a>(v: &'a Value, segs: &[Seg]) -> Option<&'a Value> {
    segs.iter().try_fold(v, |cur, s| match s {
        Seg::Key(k) => cur.get(k),
        Seg::Index(i) => cur.get(*i),
    })
}

fn walk_toml<'a>(t: &'a toml::Table, segs: &[Seg]) -> Option<&'a toml::Value> {
    let (first, rest) = segs.split_first()?;
    let Seg::Key(k) = first else {
        return None;
    };
    rest.iter().try_fold(t.get(k)?, |cur, s| match s {
        Seg::Key(k) => cur.get(k.as_str()),
        Seg::Index(i) => cur.get(*i),
    })
}

/// Whether a file sets the key.
fn file_sets(path: Option<&Path>, segs: &[Seg]) -> bool {
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| t.parse::<toml::Table>().ok())
        .is_some_and(|t| walk_toml(&t, segs).is_some())
}

/// An unknown key: `USAGE`, with the keys of the same section as a hint.
fn unknown_key(key: &str) -> CasterError {
    let first = key.split(['.', '[']).next().unwrap_or("");
    let near: Vec<String> = caster_core::config::all_keys()
        .into_iter()
        .map(|d| d.key)
        .filter(|k| !first.is_empty() && k.split(['.', '[']).next() == Some(first))
        .take(8)
        .collect();
    let hint = if near.is_empty() {
        String::new()
    } else {
        format!(" (keys under {first}: {})", near.join(", "))
    };
    CasterError::new(ErrorCode::Usage, format!("unknown config key `{key}`{hint}")).with_run("caster config explain")
}

/// `config get <K>`: the effective value and where it came from (`user`, `project` or `default`).
pub(crate) fn get(ctx: &Ctx, key: &str) -> Result<ConfigGet, CasterError> {
    let key = key.trim();
    let segs = segments(key).ok_or_else(|| unknown_key(key))?;
    let doc = caster_core::config::explain(key).ok_or_else(|| unknown_key(key))?;
    let mut out = ConfigGet::default();
    // The key as asked (`owner_gates[0].name`), not its pattern (`owner_gates[].name`).
    out.key = key.to_string();
    let (value, source) = match doc.file {
        ConfigFile::User => {
            let all = serde_json::to_value(&ctx.user).unwrap_or(Value::Null);
            let file = ctx.user_file.as_deref();
            let set = file_sets(file, &segs);
            match walk_json(&all, &segs) {
                Some(v) => (v.clone(), if set { "user" } else { "default" }),
                None => (doc.default.clone(), "default"),
            }
        }
        _ => {
            let cfg = ctx.project()?;
            let all = serde_json::to_value(&cfg.config).unwrap_or(Value::Null);
            let file = site::project_file(ctx);
            let set = file_sets(file.as_deref(), &segs);
            match walk_json(&all, &segs) {
                Some(v) => (v.clone(), if set { "project" } else { "default" }),
                None => (doc.default.clone(), "default"),
            }
        }
    };
    out.value = value;
    out.source = source.to_string();
    Ok(out)
}

fn info(msg: String) -> ConfigFinding {
    let mut f = ConfigFinding::default();
    f.id = "CFG001".into();
    f.level = FindingLevel::Info;
    f.message = msg;
    f
}

/// `config validate`: every finding of the project file and of the user config. `ok` is false when any finding
/// is an error (exit 10).
pub(crate) fn validate(ctx: &Ctx) -> ConfigValidate {
    let (project, user) = crate::checks::lint_files(ctx);
    let mut findings: Vec<ConfigFinding> = Vec::new();
    match project.findings {
        Some(f) => findings.extend(f),
        None => findings.push(info(format!(
            "no {PROJECT_FILE} in {} or above it; only the user config was validated",
            site::shown(&ctx.cwd)
        ))),
    }
    for mut f in user.findings.unwrap_or_default() {
        if f.owner.is_none() {
            f.message = format!("user config: {}", f.message);
        }
        findings.push(f);
    }
    let mut out = ConfigValidate::default();
    out.ok = !findings.iter().any(|f| f.level == FindingLevel::Error);
    out.findings = findings;
    out
}

/// `config paths`: where caster reads and writes.
pub(crate) fn paths(ctx: &Ctx) -> ConfigPaths {
    let s = |p: &Path| Some(site::shown(p));
    let mut out = ConfigPaths::default();
    let file = site::project_file(ctx);
    out.project_file = file.as_deref().and_then(s);
    out.user_file = site::user_file(ctx).as_deref().and_then(s);
    out.data_dir = site::default_data_dir().as_deref().and_then(s);
    match &ctx.project {
        Some(p) => {
            out.root = s(&p.root);
            out.main_root = s(&p.main_root);
            out.ops_dir = s(&p.ops_dir);
            out.hooks_dir = s(&site::join_rel(&p.main_root, p.config.git.hooks_path.trim()));
        }
        None => {
            let site = site::Site::of(ctx);
            out.root = site.root.as_deref().and_then(s);
            out.main_root = site.main_root.as_deref().and_then(s);
            out.hooks_dir = site.hooks_dir().as_deref().and_then(s);
            out.ops_dir = s(&caster_core::config::ops_root(&ctx.user));
        }
    }
    out
}

/// `config explain <K>`: the owning file, the default and the documentation.
pub(crate) fn explain(key: &str) -> Result<KeyDoc, CasterError> {
    caster_core::config::explain(key.trim()).ok_or_else(|| unknown_key(key.trim()))
}

static SCHEMA_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*schema[ \t]*=.*$").expect("the schema line pattern compiles"));

/// The text of `caster.toml` migrated to [`CONFIG_SCHEMA`], and the schema it had (0 when it had none). `None`
/// when it is current already.
pub(crate) fn migrated(text: &str) -> Result<(u32, Option<String>), CasterError> {
    let raw: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("{PROJECT_FILE}: {}", e.message().trim()),
        )
        .with_run("caster config validate")
    })?;
    let current = i64::from(CONFIG_SCHEMA);
    match raw.get("schema") {
        Some(toml::Value::Integer(n)) if *n == current => Ok((CONFIG_SCHEMA, None)),
        Some(toml::Value::Integer(n)) if *n > current => Err(CasterError::new(
            ErrorCode::ConfigSchemaNewer,
            format!("{PROJECT_FILE} has schema {n}; this caster reads schema {CONFIG_SCHEMA} and cannot migrate down"),
        )
        .with_run("caster version")),
        Some(v) => {
            let from = v.as_integer().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
            // Only a top-level `schema` line before the first table header is the file's schema.
            let head_end = text.find("\n[").map_or(text.len(), |i| i + 1);
            let (head, tail) = text.split_at(head_end);
            let new_head = SCHEMA_LINE.replace(head, format!("schema = {CONFIG_SCHEMA}"));
            Ok((from, Some(format!("{new_head}{tail}"))))
        }
        None => Ok((0, Some(format!("schema = {CONFIG_SCHEMA}\n\n{text}")))),
    }
}

/// `config migrate`: rewrites `caster.toml` at the current schema, as one transaction (`--plan` previews it).
pub(crate) fn migrate(ctx: &Ctx) -> Result<ConfigMigrate, CasterError> {
    let file = site::project_file(ctx).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigMissing,
            format!("no {PROJECT_FILE} in {} or above it", ctx.cwd.display()),
        )
        .with_run("caster init --plan")
    })?;
    let text = read_text(&file)?;
    let (from, new) = migrated(&text)?;
    let mut out = ConfigMigrate::default();
    out.from_schema = from;
    out.to_schema = CONFIG_SCHEMA;
    let Some(new) = new else {
        out.plan = TxnPlan::default();
        return Ok(out);
    };
    let journal = journal_root(ctx, &text);
    let mut txn = Txn::begin(&journal, "config migrate")?;
    txn.write(&file, new.into_bytes(), WriteMode::Replace);
    out.plan = txn.try_plan()?;
    if !ctx.plan_only() {
        out.result = Some(txn.apply()?);
    }
    Ok(out)
}

/// `<ops>/txn/` of the project, read from the raw file when the config does not load at this schema.
fn journal_root(ctx: &Ctx, text: &str) -> PathBuf {
    if let Some(p) = &ctx.project {
        return p.ops_dir.join("txn");
    }
    let id = text
        .parse::<toml::Table>()
        .ok()
        .and_then(|t| t.get("project")?.get("id")?.as_str().map(str::to_string))
        .filter(|id| !id.trim().is_empty() && !id.contains(['/', '\\', '.']))
        .unwrap_or_else(|| "_unknown".to_string());
    caster_core::config::ops_root(&ctx.user).join(id).join("txn")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_config_key_segments() {
        assert_eq!(
            segments("owner_gates[0].name"),
            Some(vec![
                Seg::Key("owner_gates".into()),
                Seg::Index(0),
                Seg::Key("name".into())
            ])
        );
        assert_eq!(segments("gate.verify").map(|s| s.len()), Some(2));
        assert_eq!(segments("a..b"), None);
        assert_eq!(segments("a[x]"), None);
        assert_eq!(segments("a[0]b"), None);
    }

    #[test]
    fn doctor_migrate_adds_or_fixes_the_schema_line() {
        let (from, new) = migrated("[project]\nid = \"x\"\n").unwrap();
        assert_eq!(from, 0);
        assert!(new.unwrap().starts_with("schema = 1\n\n[project]"));
        let (from, new) = migrated("schema = 0\n[project]\nid = \"x\"\n").unwrap();
        assert_eq!(from, 0);
        assert_eq!(new.unwrap(), "schema = 1\n[project]\nid = \"x\"\n");
        assert_eq!(migrated("schema = 1\n").unwrap(), (1, None));
        let e = migrated("schema = 2\n").unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigSchemaNewer);
    }
}
