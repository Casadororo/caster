//! `caster init`: adopt caster in a repository, as one transaction (architecture §16).
//!
//! 1. Find the main checkout and detect the preset, the hook managers already installed and Git LFS.
//! 2. Render the templates: `caster.toml` (only when absent), the AGENTS.md and CLAUDE.md blocks, the ignore and
//!    attributes blocks, the settings fragment, the process files and the git hooks.
//! 3. Plan every write as one `Txn`: whole new files, additive managed-block merges into existing text files,
//!    a key-by-key JSON merge of `.claude/settings.json`, and the git config keys (`core.hooksPath`, and
//!    `core.longpaths` on Windows).
//! 4. Apply only after `--yes` or a `y` on a terminal; record what was added so `uninstall` can remove exactly
//!    that, and append a `txn` line to the ledger.
//!
//! A second `init` changes nothing: an existing `caster.toml` is read instead of rendered, and every other step
//! renders the same bytes. Content init did not create is never edited, except two additive changes to an
//! existing `caster.toml` that it needs to work: newly found hook directories in `git.hooks_chain` and the
//! `[executors.<name>]` blocks of `--executor`.

use crate::paths::{self, config_get, fwd, git_env, join_rel, ops_dir_of, project_journal, rel};
use crate::record::{self, RECORD_VERSION, RecStep, Record};
use crate::ui;
use caster_contracts::adopt::{InitOutput, TxnAction, TxnPlan, TxnStep};
use caster_contracts::config::{GateVerify, ProjectConfig};
use caster_contracts::input::{HooksMode, InitInput, PresetArg};
use caster_contracts::ledger::{Event, Role, Source, TxnEvent, TxnOutcome};
use caster_contracts::rules::RulesFile;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PROJECT_FILE, Preset, detect_preset};
use caster_io::fsx::{Txn, WriteMode, json_merge, managed_block, managed_blocks};
use caster_io::gitx::Git;
use caster_io::opsfs;
use caster_op::{Ctx, same_path};
use caster_templates::{TemplateCtx, render};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The rule matrix, embedded: the AGENTS.md and CLAUDE.md rules blocks are generated from it (architecture §15).
const RULES_TOML: &str = include_str!("../../../methodology/rules.toml");

/// The gate command init writes when the preset leaves `gate.verify` empty (the generic preset) and the owner gives
/// none: it passes, so the first commits go through, until the owner sets the project's own in `caster.toml`.
/// `caster_core::config` holds it, so `caster doctor` can warn while it is the gate.
pub const BOOTSTRAP_VERIFY: &str = caster_core::config::BOOTSTRAP_VERIFY;

/// The longest gate command `--verify` takes.
const VERIFY_MAX: usize = 1000;

/// The settings file the fragment merges into, relative to the root.
pub(crate) const SETTINGS_FILE: &str = ".claude/settings.json";

/// The hooks a git repository runs (githooks(5)); a chained directory's other files are not hooks.
const GIT_HOOKS: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "post-index-change",
];

/// The hooks Git LFS installs; with LFS in use, caster's own hooks delegate to `git lfs <hook>`.
pub(crate) const LFS_HOOKS: &[&str] = &["pre-push", "post-checkout", "post-commit", "post-merge"];

/// The process files init creates when absent: template, and the `[paths]` key (or a file under a key's dir).
const PROCESS_FILES: &[(&str, &str, Option<&str>)] = &[
    ("process/methodology.md.j2", "methodology", None),
    ("process/STATUS.md.j2", "status", None),
    ("process/DECISIONS.md.j2", "decisions", None),
    ("process/plan.toml.j2", "plan", None),
    ("process/pipeline_log.md.j2", "pipeline_log", None),
    ("process/briefs/_TEMPLATE.md.j2", "briefs", Some("_TEMPLATE.md")),
    ("process/reviews/README.md.j2", "reviews", Some("README.md")),
];

/// The parsed rule matrix.
pub(crate) fn rules() -> RulesFile {
    RulesFile::parse(RULES_TOML).unwrap_or_default()
}

/// The name of a preset, as `--preset` and the templates spell it.
pub fn preset_name(p: Preset) -> &'static str {
    match p {
        Preset::Rust => "rust",
        Preset::Node => "node",
        Preset::Python => "python",
        Preset::Go => "go",
        Preset::Dotnet => "dotnet",
        Preset::Generic => "generic",
    }
}

fn preset_of(arg: PresetArg, root: &Path) -> &'static str {
    match arg {
        PresetArg::Rust => "rust",
        PresetArg::Node => "node",
        PresetArg::Python => "python",
        PresetArg::Go => "go",
        PresetArg::Dotnet => "dotnet",
        PresetArg::Generic => "generic",
        _ => preset_name(detect_preset(root)),
    }
}

/// A file-name slug of a directory name, for `project.id`: lowercase letters, digits, `.`, `_` and `-`, starting
/// alphanumeric, at most 64 characters.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed: String = out
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .trim_end_matches('-')
        .chars()
        .take(64)
        .collect();
    if trimmed.is_empty() { "project".into() } else { trimmed }
}

fn is_slug(s: &str) -> bool {
    s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The command string of `gate.verify` whose digest keys `gate.log`: the command, or the steps joined with
/// ` && ` (the form `merge finish` and the gate use).
pub fn verify_command(v: &GateVerify) -> String {
    v.command()
}

// ---------------------------------------------------------------------------------------------------------------
// Detection.

/// What init found before planning (architecture §16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Detection {
    /// Previous hook directories, as `git.hooks_chain` records them.
    pub chain: Vec<String>,
    /// The chained managers, by name, for the plan.
    pub managers: Vec<String>,
    /// The hook names present in the chained directories.
    pub hook_names: BTreeSet<String>,
    pub lfs: bool,
}

/// A `git.hooks_chain` entry as a directory, as the generated hooks resolve it (`hooks/common.part.j2`).
pub(crate) fn chain_dir(entry: &str, root: &Path, common: &Path) -> PathBuf {
    let e = entry.trim();
    let p = Path::new(e);
    if p.is_absolute() || e.starts_with('/') {
        return p.to_path_buf();
    }
    if e == ".git" {
        return common.to_path_buf();
    }
    if let Some(rest) = e.strip_prefix(".git/") {
        return join_rel(common, rest);
    }
    join_rel(root, e)
}

/// The hooks in a directory: regular files named as git hooks (no `.sample`), except the hooks Git LFS itself
/// installed, which caster's own hooks replace by delegating to `git lfs` (chaining them too would run LFS twice).
fn hooks_in(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !GIT_HOOKS.contains(&name.as_str()) || !e.path().is_file() {
            continue;
        }
        let text = std::fs::read(e.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let lfs_only = text.contains("git lfs ") && text.contains("git-lfs") && !text.contains("caster");
        if !lfs_only {
            out.insert(name);
        }
    }
    out
}

/// Whether `.gitattributes` routes any path through the LFS filter.
fn uses_lfs(root: &Path) -> bool {
    std::fs::read_to_string(root.join(".gitattributes")).is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .any(|l| l.split_whitespace().any(|w| w == "filter=lfs"))
    })
}

/// Whether git checks text files out with CRLF here: the effective `core.autocrlf` is true. Unset, `false`,
/// `input` or unreadable all mean no.
fn autocrlf(ctx: &Ctx, root: &Path) -> Result<bool, CasterError> {
    let out = paths::git(&ctx.env, root, &["config", "--get", "core.autocrlf"])?;
    let value = out.stdout.trim().to_ascii_lowercase();
    Ok(out.code == Some(0) && matches!(value.as_str(), "true" | "yes" | "on" | "1"))
}

/// The files at the repository root that init merges a block into, each pinned to LF by the root
/// `.gitattributes` unless it keeps its own endings ([`own_eol`]).
const ROOT_MERGED: &[&str] = &["AGENTS.md", ".gitignore", ".gitattributes"];
/// The same, under `.claude/`, pinned by `.claude/.gitattributes`.
const CLAUDE_MERGED: &[&str] = &[".gitattributes", ".gitignore", "settings.json"];

/// The files of `names` in `dir` that keep their own line endings: each exists before this init and the caster
/// block of `dir/.gitattributes` does not pin it yet. Such a file is the adopter's; init merges its block in the
/// endings the file has, and an `eol=lf` rule would make git warn about (and convert) a CRLF work-tree copy. A
/// file init creates gets the rule, and keeps it on every later init because the block names it.
fn own_eol(dir: &Path, names: &[&str]) -> Vec<String> {
    let block = std::fs::read_to_string(dir.join(".gitattributes"))
        .ok()
        .and_then(|text| {
            managed_blocks(&text)
                .into_iter()
                .find(|(name, _, _)| name == "gitattributes")
                .map(|(_, _, body)| body)
        })
        .unwrap_or_default();
    names
        .iter()
        .filter(|name| {
            let pattern = caster_templates::attr_pattern(name, "");
            let pinned = block
                .lines()
                .any(|l| l.split_whitespace().next() == Some(pattern.as_str()));
            dir.join(name).exists() && !pinned
        })
        .map(|name| (*name).to_string())
        .collect()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    same_path(a, b) || a == b
}

/// Detects the hook managers and LFS of a repository. `own` is caster's hooks directory (`git.hooks_path`), which
/// is never chained.
pub(crate) fn detect(ctx: &Ctx, root: &Path, common: &Path, own: &str) -> Result<Detection, CasterError> {
    let mut d = Detection {
        lfs: uses_lfs(root),
        ..Detection::default()
    };
    let own_dir = chain_dir(own, root, common);
    let exists = |rel: &str| root.join(rel).exists();
    let husky = exists(".husky");
    let lefthook = ["lefthook.yml", "lefthook.yaml", ".lefthook.yml", ".lefthook.yaml"]
        .iter()
        .any(|f| exists(f));
    let precommit = exists(".pre-commit-config.yaml");

    if let Some(hp) = paths::config_effective_path(&ctx.env, root, "core.hooksPath")?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
    {
        let dir = chain_dir(&hp, root, common);
        if !same_dir(&dir, &own_dir) {
            let names = hooks_in(&dir);
            let label = if husky || hp.contains(".husky") {
                format!("husky (core.hooksPath {hp})")
            } else {
                format!("core.hooksPath {hp}")
            };
            d.chain.push(hp);
            d.managers.push(label);
            d.hook_names.extend(names);
        }
    }
    let git_hooks = common.join("hooks");
    let names = hooks_in(&git_hooks);
    if !names.is_empty() && !same_dir(&git_hooks, &own_dir) {
        let already = d
            .chain
            .iter()
            .any(|c| same_dir(&chain_dir(c, root, common), &git_hooks));
        if !already {
            let list = names.iter().cloned().collect::<Vec<_>>().join(", ");
            let label = if lefthook {
                format!("lefthook (.git/hooks: {list})")
            } else if precommit {
                format!("pre-commit (.git/hooks: {list})")
            } else {
                format!(".git/hooks ({list})")
            };
            d.chain.push(".git/hooks".into());
            d.managers.push(label);
            d.hook_names.extend(names);
        }
    }
    Ok(d)
}

// ---------------------------------------------------------------------------------------------------------------
// The project config.

/// The config init plans with, and the change to `caster.toml` it implies.
struct Config {
    cfg: ProjectConfig,
    preset: &'static str,
    /// The gate command `gate.verify` holds once the plan applies.
    verify: String,
    /// The text to write to `caster.toml`, when it changes.
    write: Option<(String, WriteMode)>,
    /// The chained managers' names, for the output.
    chained: Vec<String>,
    /// The hook directories this init chains that the config did not record yet.
    fresh_chain: Vec<String>,
}

/// An `[executors.<name>]` name: a lowercase key.
fn check_executor(name: &str) -> Result<(), CasterError> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(CasterError::new(
            ErrorCode::Usage,
            format!("--executor {name:?}: an executor name is lowercase letters, digits, '-' and '_'"),
        ))
    }
}

/// The gate command of `--verify`, checked: trimmed, one line, not empty, at most [`VERIFY_MAX`] characters. `None`
/// when the flag is absent.
fn given_verify(input: &InitInput) -> Result<Option<String>, CasterError> {
    let Some(raw) = input.verify.as_deref() else {
        return Ok(None);
    };
    let v = raw.trim();
    let problem = if v.is_empty() {
        Some("is empty: give the gate command, or leave --verify out")
    } else if v.contains(['\n', '\r']) {
        Some("is not one line")
    } else if v.chars().count() > VERIFY_MAX {
        Some("is longer than 1000 characters")
    } else {
        None
    };
    match problem {
        Some(p) => Err(CasterError::new(ErrorCode::Usage, format!("--verify {p}"))),
        None => Ok(Some(v.to_string())),
    }
}

/// Whether a template value of `gate.verify` holds no command.
fn verify_is_empty(v: Option<&Value>) -> bool {
    v.is_none_or(|v| match v {
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.iter().all(|x| x.as_str().is_none_or(|s| s.trim().is_empty())),
        _ => true,
    })
}

/// The executor tools of a preset, the default `tools` of a new `[executors.<name>]` block.
fn executor_tools(preset: &str) -> Vec<String> {
    caster_templates::preset(preset)
        .ok()
        .and_then(|p| p.pointer("/executor/tools").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_else(|| vec!["git".to_string()])
}

fn config_new(
    ctx: &Ctx,
    input: &InitInput,
    root: &Path,
    branch: Option<&str>,
    det: &Detection,
) -> Result<Config, CasterError> {
    let preset = preset_of(input.preset, root);
    let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) if is_slug(id) => id.to_string(),
        Some(id) => {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "--id {id:?} is not a slug: use letters, digits, '.', '_' and '-' (at most 64), starting alphanumeric"
                ),
            ));
        }
        None => slug(
            &root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
    };
    let mut t = caster_templates::init_ctx(preset, &id)?;
    if let Some(verify) = given_verify(input)? {
        t.set("gate.verify", json!(verify));
    }
    if let Some(lang) = input.lang.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        t.set("project.owner_language", json!(lang));
    }
    if let Some(b) = branch.filter(|b| *b != "main") {
        t.set("git.integration_branch", json!(b));
        t.set("git.push_refs", json!([b]));
        t.set("git.protected", json!([b, "release/*"]));
    }
    t.set("git.hooks_chain", json!(det.chain));
    let tools = executor_tools(preset);
    let mut execs = Vec::new();
    for name in &input.executors {
        let name = name.trim();
        check_executor(name)?;
        if !execs.iter().any(|e: &Value| e["name"] == name) {
            execs
                .push(json!({"name": name, "brief_max_words": 300, "tools": tools, "forbidden_terms": [], "hide": []}));
        }
    }
    t.insert("executors", Value::Array(execs));
    if verify_is_empty(t.get("gate.verify")) && ui::interactive(ctx) && !ctx.opts.yes {
        let answer = ui::ask(
            "The project's gate command (gate.verify), for example `make test`; empty for a bootstrap that passes until you set it:",
        );
        if !answer.is_empty() {
            t.set("gate.verify", json!(answer));
        }
    }
    // No command from the preset or the owner: the bootstrap, which passes until the owner sets the project's own.
    if verify_is_empty(t.get("gate.verify")) {
        t.set("gate.verify", json!(BOOTSTRAP_VERIFY));
    }
    let text = render("caster.toml.j2", &t)?;
    let cfg: ProjectConfig = toml::from_str(&text).map_err(|e| {
        CasterError::new(
            ErrorCode::Internal,
            format!("the rendered caster.toml does not parse: {}", e.message()),
        )
    })?;
    Ok(Config {
        verify: verify_command(&cfg.gate.verify),
        cfg,
        preset,
        write: Some((text, WriteMode::Create)),
        chained: det.managers.clone(),
        fresh_chain: det.chain.clone(),
    })
}

fn config_existing(
    input: &InitInput,
    file: &Path,
    root: &Path,
    common: &Path,
    det: &Detection,
) -> Result<Config, CasterError> {
    let cfg = match caster_core::config::Project::load(file) {
        Ok(p) => p.cfg,
        // A config from a newer caster is not this version's to read, let alone to extend.
        Err(e) if e.code == ErrorCode::ConfigSchemaNewer => return Err(e),
        // Invalid (an empty gate.verify, which the owner sets later): the values as written.
        Err(_) => paths::read_config_lenient(file)?,
    };
    if let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && id != cfg.project.id
    {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "caster.toml already sets project.id = {:?}; change it there, not with --id",
                cfg.project.id
            ),
        ));
    }
    if let Some(lang) = input.lang.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && lang != cfg.project.owner_language
    {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "caster.toml already sets project.owner_language = {:?}; change it there, not with --lang",
                cfg.project.owner_language
            ),
        ));
    }
    let verify = verify_command(&cfg.gate.verify);
    if let Some(given) = given_verify(input)?
        && given != verify.trim()
    {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "caster.toml already sets gate.verify; change it there, not with --verify",
        ));
    }
    let preset = preset_of(input.preset, root);
    let new_chain: Vec<String> = det
        .chain
        .iter()
        .filter(|c| {
            !cfg.git
                .hooks_chain
                .iter()
                .any(|x| x == *c || same_dir(&chain_dir(x, root, common), &chain_dir(c, root, common)))
        })
        .cloned()
        .collect();
    let mut new_execs = Vec::new();
    for name in &input.executors {
        let name = name.trim();
        check_executor(name)?;
        if !cfg.executors.contains_key(name) && !new_execs.iter().any(|n: &String| n == name) {
            new_execs.push(name.to_string());
        }
    }
    let text = std::fs::read_to_string(file)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", file.display(), e.kind())))?;
    let mut cfg = cfg;
    let write = if new_chain.is_empty() && new_execs.is_empty() {
        None
    } else {
        let tools = executor_tools(preset);
        let edited = edit_config(&text, &new_chain, &new_execs, &tools)?;
        cfg.git.hooks_chain.extend(new_chain.iter().cloned());
        Some((edited, WriteMode::Replace))
    };
    // The managers of the chain the config records, named as found when they are still there.
    let chained = cfg
        .git
        .hooks_chain
        .iter()
        .map(|c| {
            det.chain
                .iter()
                .position(|x| x == c)
                .and_then(|i| det.managers.get(i).cloned())
                .unwrap_or_else(|| c.clone())
        })
        .collect();
    Ok(Config {
        verify,
        cfg,
        preset,
        write,
        chained,
        fresh_chain: new_chain,
    })
}

/// Adds hook directories to `git.hooks_chain` and `[executors.<name>]` blocks to an existing `caster.toml`,
/// keeping everything else as written.
fn edit_config(text: &str, chain: &[String], execs: &[String], tools: &[String]) -> Result<String, CasterError> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        CasterError::new(ErrorCode::ConfigInvalid, format!("caster.toml: {}", e.message()))
    })?;
    let invalid = |what: &str| CasterError::new(ErrorCode::ConfigInvalid, format!("caster.toml: {what}"));
    if !chain.is_empty() {
        let git = doc
            .entry("git")
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| invalid("[git] is not a table"))?;
        let item = git.entry("hooks_chain").or_insert(value(Array::new()));
        let arr = item
            .as_array_mut()
            .ok_or_else(|| invalid("git.hooks_chain is not an array"))?;
        for c in chain {
            if !arr.iter().any(|v| v.as_str() == Some(c)) {
                arr.push(c.as_str());
            }
        }
    }
    if !execs.is_empty() {
        let execs_item = doc.entry("executors").or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        });
        let table = execs_item
            .as_table_mut()
            .ok_or_else(|| invalid("[executors] is not a table"))?;
        for name in execs {
            let mut t = Table::new();
            t.insert("enabled", value(true));
            t.insert("brief_max_words", value(300));
            t.insert("forbidden_terms", value(Array::new()));
            let mut arr = Array::new();
            for tool in tools {
                arr.push(tool.as_str());
            }
            t.insert("tools", value(arr));
            t.insert("hide", value(Array::new()));
            table.insert(name, Item::Table(t));
        }
    }
    Ok(doc.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// Rendering.

/// The template variables of a project config: the init defaults with the config's sections laid over them.
pub(crate) fn template_ctx(preset: &str, cfg: &ProjectConfig, lfs: bool) -> Result<TemplateCtx, CasterError> {
    let mut t = caster_templates::init_ctx(preset, &cfg.project.id)?;
    let to = |v: Result<Value, serde_json::Error>| {
        v.map_err(|_| CasterError::new(ErrorCode::Internal, "the project config does not serialise"))
    };
    t.insert("project", to(serde_json::to_value(&cfg.project))?);
    t.insert("git", to(serde_json::to_value(&cfg.git))?);
    t.insert("gate", to(serde_json::to_value(&cfg.gate))?);
    t.insert("lane", to(serde_json::to_value(&cfg.lane))?);
    t.insert("merge", to(serde_json::to_value(&cfg.merge))?);
    t.insert("brief", to(serde_json::to_value(&cfg.brief))?);
    t.insert("paths", to(serde_json::to_value(&cfg.paths))?);
    t.set(
        "gate.verify_sha8",
        json!(caster_io::gatelog::verify_digest(&verify_command(&cfg.gate.verify))),
    );
    t.insert("lfs", json!(lfs));
    Ok(t.with_rules(&rules()))
}

/// The settings fragment as JSON.
pub(crate) fn settings_fragment(t: &TemplateCtx) -> Result<Value, CasterError> {
    let text = render("settings.fragment.json", t)?;
    serde_json::from_str(&text)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the rendered settings fragment is not JSON"))
}

/// The managed block of a fragment file, as merge text: `# >>> caster <name>` … `# <<< caster <name>`.
fn fragment_block(name: &str, template: &str, t: &TemplateCtx) -> Result<String, CasterError> {
    let body = render(template, t)?;
    Ok(managed_block("", name, "#", &body))
}

/// The blocks of a merge text, as `(name, comment)`.
fn blocks_of(text: &str) -> Vec<(String, String)> {
    managed_blocks(text).into_iter().map(|(n, c, _)| (n, c)).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Planning.

/// One planned write, kept to record what applied.
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub path: PathBuf,
    pub action: TxnAction,
    pub created: bool,
    pub blocks: Vec<(String, String)>,
    pub key: Option<(String, Option<String>, String)>,
}

/// A transaction with the list of its planned writes.
pub(crate) struct Plan {
    pub txn: Txn,
    pub planned: Vec<Planned>,
    /// Steps shown in the plan that nothing applies (a refused settings merge).
    pub refused: Vec<TxnStep>,
}

impl Plan {
    pub(crate) fn new(txn: Txn) -> Self {
        Self {
            txn,
            planned: Vec::new(),
            refused: Vec::new(),
        }
    }

    pub(crate) fn file(&mut self, path: PathBuf, bytes: Vec<u8>, mode: WriteMode, exec: bool) {
        let created = !path.exists();
        let (action, blocks) = match mode {
            WriteMode::Merge => (TxnAction::Merge, blocks_of(&String::from_utf8_lossy(&bytes))),
            WriteMode::JsonMerge => (TxnAction::JsonMerge, Vec::new()),
            WriteMode::Replace => (TxnAction::Replace, Vec::new()),
            _ => (TxnAction::Create, Vec::new()),
        };
        if exec {
            self.txn.write_exec(&path, bytes, mode);
        } else {
            self.txn.write(&path, bytes, mode);
        }
        self.planned.push(Planned {
            path,
            action,
            created,
            blocks,
            key: None,
        });
    }

    /// A JSON settings merge, or a refused step listing the entries to add by hand when the file cannot be
    /// merged (comments, not JSON, or not re-serialising identically).
    pub(crate) fn json(&mut self, path: PathBuf, fragment: &Value, shown: &str) {
        let current = std::fs::read(&path).ok();
        let text = current.as_deref().map(String::from_utf8_lossy).unwrap_or_default();
        match json_merge(&text, fragment) {
            Ok(_) => {
                let bytes = serde_json::to_vec(fragment).unwrap_or_default();
                self.file(path, bytes, WriteMode::JsonMerge, false);
            }
            Err(e) => {
                let mut s = TxnStep::default();
                s.path = shown.to_string();
                s.action = TxnAction::JsonMerge;
                s.diff = format!(
                    "refused: {}\nAdd these entries to {shown} by hand:\n{}\n",
                    e.message,
                    serde_json::to_string_pretty(fragment).unwrap_or_default()
                );
                self.refused.push(s);
            }
        }
    }

    pub(crate) fn git_config(&mut self, ctx: &Ctx, file: &Path, key: &str, value: &str) -> Result<(), CasterError> {
        let old = config_get(&ctx.env, file, key)?;
        self.txn.git_config(file, key, value);
        self.planned.push(Planned {
            path: file.to_path_buf(),
            action: TxnAction::GitConfig,
            created: false,
            blocks: Vec::new(),
            key: Some((key.to_string(), old, value.to_string())),
        });
        Ok(())
    }

    /// Unsets a git config key in a config file, in the transaction (rollback sets the old value again).
    pub(crate) fn git_config_unset(&mut self, file: &Path, key: &str) {
        self.txn.git_config_unset(file, key);
        self.planned.push(Planned {
            path: file.to_path_buf(),
            action: TxnAction::GitConfig,
            created: false,
            blocks: Vec::new(),
            key: None,
        });
    }

    /// The plan, with the refused steps, paths relative to `root` where they are inside it.
    pub(crate) fn plan(&self, root: Option<&Path>) -> TxnPlan {
        let mut plan = self.txn.plan();
        plan.steps.extend(self.refused.iter().cloned());
        if let Some(root) = root {
            relativise(&mut plan, root);
        }
        plan
    }
}

/// What applied, for the record: each planned write whose path the result lists.
pub(crate) fn applied_steps(planned: &[Planned], result: &caster_contracts::adopt::TxnResult) -> Vec<RecStep> {
    let applied: Vec<String> = result.applied.iter().map(|p| norm(p)).collect();
    let mut out = Vec::new();
    for p in planned {
        let abs = std::path::absolute(&p.path).unwrap_or_else(|_| p.path.clone());
        let key = norm(&abs.to_string_lossy());
        if !applied.contains(&key) {
            continue;
        }
        let mut s = RecStep {
            path: abs.to_string_lossy().into_owned(),
            action: p.action,
            created: p.created,
            blocks: p.blocks.clone(),
            ..RecStep::default()
        };
        if let Some((k, old, new)) = &p.key {
            s.key = Some(k.clone());
            s.old = old.clone();
            s.new = Some(new.clone());
        } else {
            s.after_sha256 = std::fs::read(&abs).ok().map(|b| caster_io::fsx::sha256_hex(&b));
        }
        if p.action == TxnAction::JsonMerge {
            s.json_edits = result
                .json_edits
                .iter()
                .filter(|e| norm(&e.file) == key)
                .cloned()
                .collect();
        }
        out.push(s);
    }
    out
}

fn norm(p: &str) -> String {
    let s = p.replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Paths and diff headers relative to `root`, for a plan that reads the same on every machine.
pub(crate) fn relativise(plan: &mut TxnPlan, root: &Path) {
    let abs = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let prefix = format!("{}/", fwd(&abs).trim_end_matches('/'));
    for s in &mut plan.steps {
        let p = PathBuf::from(&s.path);
        if p.is_absolute() {
            s.path = rel(&abs, &p);
        }
        s.diff = s
            .diff
            .replacen(&format!("a/{prefix}"), "a/", 1)
            .replacen(&format!("b/{prefix}"), "b/", 1);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The op.

/// The repository's main checkout and its git common dir. A linked worktree or a bare repository is refused:
/// adoption belongs to the main checkout.
fn repo_roots(ctx: &Ctx) -> Result<(Git, PathBuf, PathBuf), CasterError> {
    let git = Git::open_with(&ctx.cwd, git_env(&ctx.env)).map_err(|_| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("{} is not inside a git repository", ctx.cwd.display()),
        )
        .with_run("git init")
    })?;
    let root = git.toplevel().to_path_buf();
    let common = git.common_dir()?;
    if !root.join(".git").exists() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "caster init runs in a repository's work tree, not in a bare repository",
        ));
    }
    let main = common.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
    if common.file_name().is_some_and(|n| n == ".git") && !same_dir(&main, &root) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "this is a linked worktree; run caster init in the main checkout, {}",
                main.display()
            ),
        ));
    }
    Ok((git, root, common))
}

/// `caster init`.
pub(crate) fn run(ctx: &Ctx, input: InitInput) -> Result<InitOutput, CasterError> {
    let (git, root, common) = repo_roots(ctx)?;
    let file = root.join(PROJECT_FILE);
    let existing = file.is_file();
    let own_hooks = if existing {
        paths::read_config_lenient(&file)
            .map(|c| c.git.hooks_path)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let own_hooks = if own_hooks.trim().is_empty() {
        ProjectConfig::default().git.hooks_path
    } else {
        own_hooks
    };
    let det = detect(ctx, &root, &common, &own_hooks)?;
    let config = if existing {
        config_existing(&input, &file, &root, &common, &det)?
    } else {
        let branch = git.current_branch().ok().flatten();
        config_new(ctx, &input, &root, branch.as_deref(), &det)?
    };
    let cfg = &config.cfg;

    if input.hooks == HooksMode::Refuse && !config.fresh_chain.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "hooks already run here ({}); setting core.hooksPath would disable them",
                det.managers.join("; ")
            ),
        )
        .with_run("caster init --hooks chain"));
    }

    let ops_dir = ops_dir_of(&ctx.user, &cfg.project.id);
    // An uninstall cut short after its transaction still holds records that describe files now gone.
    crate::uninstall::finish_before_init(ctx, &ops_dir)?;
    let journal = project_journal(&ops_dir);
    let txn = Txn::begin(&journal, "init")?
        .with_git_env(git_env(&ctx.env))
        .confine(&root);
    let mut plan = Plan::new(txn);
    let t = template_ctx(config.preset, cfg, det.lfs)?;

    if let Some((text, mode)) = &config.write {
        plan.file(file.clone(), text.clone().into_bytes(), *mode, false);
    }
    let crlf = autocrlf(ctx, &root)?;
    for (name, template) in [("AGENTS.md", "AGENTS.md.j2"), ("CLAUDE.md", "CLAUDE.md.j2")] {
        let path = root.join(name);
        let text = render(template, &t)?;
        if path.exists() {
            // A merge keeps the file's own line endings.
            plan.file(path, text.into_bytes(), WriteMode::Merge, false);
        } else if name == "CLAUDE.md" && crlf {
            // The root `.gitattributes` is visible to executors and must not name this file, so it takes the
            // endings git checks text out with here, and `git add` has nothing to convert.
            plan.file(path, text.replace('\n', "\r\n").into_bytes(), WriteMode::Create, false);
        } else {
            plan.file(path, text.into_bytes(), WriteMode::Create, false);
        }
    }
    plan.file(
        root.join(".gitignore"),
        fragment_block("gitignore", "gitignore.fragment", &t)?.into_bytes(),
        WriteMode::Merge,
        false,
    );
    // The agents' worktree dir is ignored from inside `.claude/`, which the executors' sparse tree hides: the
    // root `.gitignore` is visible to them and must not name the primary (architecture §12.4).
    plan.file(
        root.join(".claude").join(".gitignore"),
        fragment_block("gitignore", "claude.gitignore.fragment", &t)?.into_bytes(),
        WriteMode::Merge,
        false,
    );
    // LF for the text files init writes: the root rules name only what executors may see; the files under
    // `.claude/` get theirs from inside it. A file of the adopter's that init merges into keeps its endings.
    let claude_dir = root.join(".claude");
    for (dir, template, names) in [
        (&root, "gitattributes.fragment", ROOT_MERGED),
        (&claude_dir, "claude.gitattributes.fragment", CLAUDE_MERGED),
    ] {
        let to = t.clone().with("own_eol", json!(own_eol(dir, names)));
        plan.file(
            dir.join(".gitattributes"),
            fragment_block("gitattributes", template, &to)?.into_bytes(),
            WriteMode::Merge,
            false,
        );
    }
    plan.json(join_rel(&root, SETTINGS_FILE), &settings_fragment(&t)?, SETTINGS_FILE);
    let path_values = serde_json::to_value(&cfg.paths).unwrap_or_default();
    for (template, key, leaf) in PROCESS_FILES {
        let Some(base) = path_values.get(*key).and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if base.is_empty() || base.starts_with("@ops/") {
            continue;
        }
        let mut path = join_rel(&root, base);
        if let Some(leaf) = leaf {
            path = path.join(leaf);
        }
        if !path.exists() {
            plan.file(path, render(template, &t)?.into_bytes(), WriteMode::Create, false);
        }
    }
    let hooks_dir = join_rel(&root, &cfg.git.hooks_path);
    for (hook, template) in [
        ("pre-commit", "hooks/pre-commit.sh.j2"),
        ("pre-push", "hooks/pre-push.sh.j2"),
    ] {
        plan.file(
            hooks_dir.join(hook),
            render(template, &t)?.into_bytes(),
            WriteMode::Replace,
            true,
        );
    }
    let mut extra: BTreeSet<String> = det.hook_names.clone();
    // A chain recorded earlier still needs its hooks, even when its directory has none right now.
    for c in &cfg.git.hooks_chain {
        extra.extend(hooks_in(&chain_dir(c, &root, &common)));
    }
    extra.remove("pre-commit");
    extra.remove("pre-push");
    if det.lfs {
        for hook in &LFS_HOOKS[1..] {
            let tl = t.clone().with("hook", json!(hook));
            plan.file(
                hooks_dir.join(hook),
                render("hooks/lfs.sh.j2", &tl)?.into_bytes(),
                WriteMode::Replace,
                true,
            );
            extra.remove(*hook);
        }
    }
    for hook in &extra {
        let tp = t.clone().with("hook", json!(hook));
        plan.file(
            hooks_dir.join(hook),
            render("hooks/passthrough.sh.j2", &tp)?.into_bytes(),
            WriteMode::Replace,
            true,
        );
    }
    let config_file = common.join("config");
    plan.git_config(ctx, &config_file, "core.hooksPath", &cfg.git.hooks_path)?;
    if cfg!(windows) {
        plan.git_config(ctx, &config_file, "core.longpaths", "true")?;
    }

    let mut out = InitOutput::default();
    out.preset = config.preset.to_string();
    out.chained = config.chained.clone();
    out.lfs = det.lfs;
    out.bootstrap = config.verify == BOOTSTRAP_VERIFY;
    out.verify = config.verify.clone();
    out.plan = plan.plan(Some(&root));
    if !ui::confirmed(ctx, &out.plan, "Apply these changes?") {
        return Ok(out);
    }
    let txn_id = plan.txn.id().to_string();
    let Plan { txn, planned, .. } = plan;
    let result = {
        // The journal and the record live in the ops dir (architecture §5).
        let _lock = opsfs::lock(&ops_dir)?;
        let result = txn.apply()?;
        let applied = applied_steps(&planned, &result);
        let rec = Record {
            v: RECORD_VERSION,
            id: txn_id.clone(),
            txn: Some(txn_id.clone()),
            label: "init".into(),
            created: Some(ctx.now()),
            project: cfg.project.id.clone(),
            root: root.to_string_lossy().into_owned(),
            steps: applied,
            plugin: None,
        };
        record::write(&record::dir_of(&journal), &rec).map_err(|e| {
            CasterError::new(
                e.code,
                format!(
                    "init applied as transaction {txn_id}, but its record for uninstall was not written: {}",
                    e.message
                ),
            )
            .with_run(&format!("caster rollback {txn_id}"))
        })?;
        result
    };
    ledger_txn(ctx, &ops_dir, "init", "init", &txn_id, TxnOutcome::Applied);
    out.result = Some(result);
    Ok(out)
}

/// The role a CLI ledger line names for this invocation.
pub(crate) fn cli_role(ctx: &Ctx) -> Role {
    if ctx.caps.owner_act {
        Role::Owner
    } else {
        ctx.env.role_hint.unwrap_or(Role::Interactive)
    }
}

/// Appends a `txn` line to a project's ledger: written by op `op`, about transaction `txn` of label `label`. Best
/// effort: the transaction itself is what counts, and its journal records it either way.
pub(crate) fn ledger_txn(ctx: &Ctx, ops_dir: &Path, op: &str, label: &str, txn: &str, outcome: TxnOutcome) {
    let mut ev = TxnEvent::default();
    ev.txn = txn.to_string();
    ev.label = label.to_string();
    ev.outcome = outcome;
    if let Ok(l) = caster_io::ledger::Ledger::open(ops_dir) {
        let _ = l.append_at(ctx.now(), Event::Txn(ev), Source::cli(op, cli_role(ctx)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_slug_of_directory_names() {
        assert_eq!(slug("Acme API"), "acme-api");
        assert_eq!(slug("work"), "work");
        assert_eq!(slug("--x__y.z--"), "x__y.z");
        assert_eq!(slug("çãø"), "project");
        assert!(is_slug(&slug(&"a".repeat(100))));
    }

    #[test]
    fn adopt_verify_command_joins_steps() {
        assert_eq!(verify_command(&GateVerify::Command("make test".into())), "make test");
        let steps: GateVerify = serde_json::from_value(json!(["a", "", "b"])).unwrap();
        assert_eq!(verify_command(&steps), "a && b");
    }

    #[test]
    fn adopt_edit_config_adds_chain_and_executors_only() {
        let text = "schema = 1 # keep\n\n[project]\nid = \"x\"\n\n[gate]\nverify = \"true\"\n";
        let out = edit_config(text, &[".git/hooks".into()], &["kimi".into()], &["git".into()]).unwrap();
        assert!(out.starts_with("schema = 1 # keep\n"), "{out}");
        let cfg: ProjectConfig = toml::from_str(&out).unwrap();
        assert_eq!(cfg.git.hooks_chain, [".git/hooks"]);
        assert!(cfg.executors["kimi"].enabled);
        assert_eq!(cfg.executors["kimi"].tools, ["git"]);
        let again = edit_config(&out, &[".git/hooks".into()], &[], &[]).unwrap();
        assert_eq!(
            toml::from_str::<ProjectConfig>(&again).unwrap().git.hooks_chain.len(),
            1
        );
    }

    #[test]
    fn adopt_chain_dir_resolves_like_the_hooks() {
        let root = Path::new("/r");
        let common = Path::new("/r/.git");
        assert_eq!(chain_dir(".git/hooks", root, common), common.join("hooks"));
        assert_eq!(chain_dir(".husky/_", root, common), root.join(".husky").join("_"));
        assert_eq!(chain_dir(".git", root, common), common.to_path_buf());
    }

    #[test]
    fn adopt_rules_toml_is_embedded() {
        let r = rules();
        assert!(r.get("R-LOC-01").is_some());
    }
}
