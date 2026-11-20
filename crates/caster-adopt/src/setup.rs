//! `caster setup`: the machine side of adoption, as one transaction plus the plugin calls (architecture §10.1,
//! §16).
//!
//! The transaction (journaled in `<data_local_dir>/caster/txn/`) covers the user config's `[projects.<id>]`
//! entry, with `--executor <N>` one `[[executors]]` entry per preset kind the project allows (kept when one
//! exists), the materialised local marketplace with absolute command paths and the tree-hash version, and with
//! `--economy` the economy profile at project scope. Then, through `ctx.providers.plugins` only:
//!
//! - `--plugin local` (default): add the marketplace (once per machine: a second project's setup finds it added)
//!   and install `caster@caster-local` at local scope in the project; when the installed version differs from
//!   `<crate version>+<sha8>`, update, and if the installed copy still differs (fact V17), uninstall and
//!   reinstall;
//! - `--plugin github`: add `Casadororo/caster` and install `caster@caster-team` at project scope;
//! - `--plugin none`: no plugin call.
//!
//! The record of what setup added ([`crate::record`]) is written as soon as the transaction applies and again
//! after each plugin addition, so a plugin call that fails leaves `uninstall --scope machine` able to remove the
//! rest. Re-running `setup` after installing a new binary is the upgrade path.

use crate::init::{self, Plan, SETTINGS_FILE, applied_steps, ledger_txn};
use crate::paths::{fwd, join_rel, machine_journal, marketplace_dir, user_config_file};
use crate::plugin::{
    GITHUB_MARKETPLACE, GITHUB_SOURCE, LOCAL_MARKETPLACE, PLUGIN_NAME, materialise, materialised_command, plugin_id,
    plugin_version,
};
use crate::record::{self, ExecutorRec, PluginRec, RECORD_VERSION, RecStep, Record};
use crate::ui;
use caster_contracts::adopt::{PluginInfo, Scope, SetupOutput, TxnAction};
use caster_contracts::input::{PluginMode, SetupInput};
use caster_contracts::ledger::TxnOutcome;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::{Txn, WriteMode};
use caster_op::{Ctx, ProjectHandle};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The economy profile's auto-compact window, in tokens: compaction starts at the size of a standard context
/// window even on a model with a larger one, which keeps every turn's cache reads small.
pub const ECONOMY_AUTO_COMPACT_WINDOW: u64 = 200_000;

/// The running binary, the command the materialised plugin names (architecture §9).
pub(crate) fn caster_exe() -> Result<PathBuf, CasterError> {
    std::env::current_exe()
        .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot find the path of the running caster binary"))
}

fn mode_word(m: PluginMode) -> &'static str {
    match m {
        PluginMode::Local => "local",
        PluginMode::Github => "github",
        PluginMode::None => "none",
        _ => "local",
    }
}

/// The executor kinds `setup --executor` configures: the presets. A `generic` executor needs a command template,
/// which only a hand edit gives.
const PRESET_KINDS: &[&str] = &["kimi", "codex"];

/// The `[[executors]]` entries `setup --executor` would add for this project, with the defaults of
/// docs/design/app.md §10.8 (owner question Q-A11): `clone = "<parent of the main root>/<id>-<N>"`,
/// `home = "~/.<N>-<id>"`, `cli` the kind's command, `quota = true`. Refuses a name that is not a preset kind and a
/// name the project does not allow.
fn executor_entries(p: &ProjectHandle, names: &[String]) -> Result<Vec<ExecutorRec>, CasterError> {
    let mut out: Vec<ExecutorRec> = Vec::new();
    for raw in names {
        let name = raw.trim();
        if out.iter().any(|e| e.name == name) {
            continue;
        }
        if !PRESET_KINDS.contains(&name) {
            let shown: String = name.chars().take(64).collect();
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "--executor {shown:?}: setup configures the preset kinds (kimi, codex); a generic executor needs \
                     its command; add its entry by hand"
                ),
            )
            .with_run("caster config paths"));
        }
        if !p.config.executors.get(name).is_some_and(|x| x.enabled) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "executor {name} is not allowed by this project: allow it first ([executors.{name}] in caster.toml)"
                ),
            )
            .with_run(&format!("caster init --executor {name}")));
        }
        let parent = p.main_root.parent().ok_or_else(|| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("the main root has no parent directory for executor {name}'s clone; add its entry by hand"),
            )
        })?;
        out.push(ExecutorRec {
            name: name.to_string(),
            kind: name.to_string(),
            project: p.id.clone(),
            clone: fwd(&parent.join(format!("{}-{name}", p.id))),
            home: format!("~/.{name}-{}", p.id),
            cli: name.to_string(),
            quota: true,
        });
    }
    Ok(out)
}

/// What the user config edit does.
#[derive(Debug, Default)]
struct UserEdit {
    /// The new text, when anything changes.
    text: Option<String>,
    /// The `[projects.<id>]` entry was added (not only its `repo` updated).
    project_added: bool,
    /// The `[[executors]]` entries added.
    executors_added: Vec<ExecutorRec>,
    /// The names whose entry exists already for this project, kept as they are.
    executors_kept: Vec<String>,
}

/// The user config with this project's `[projects.<id>]` entry and the `[[executors]]` entries of `execs` that
/// are not there yet. An entry exists for a name when one names it with this project or with no project (the one
/// `caster_exec::resolve` would use).
fn user_config_edit(text: &str, id: &str, repo: &str, execs: &[ExecutorRec]) -> Result<UserEdit, CasterError> {
    use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        CasterError::new(ErrorCode::ConfigInvalid, format!("the user config: {}", e.message()))
    })?;
    let invalid = |what: &str| CasterError::new(ErrorCode::ConfigInvalid, format!("the user config: {what}"));
    let mut edit = UserEdit::default();
    let mut changed = false;
    if !doc.contains_key("schema") {
        doc.insert("schema", value(1));
    }
    let projects = doc
        .entry("projects")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| invalid("[projects] is not a table"))?;
    match projects.get_mut(id) {
        Some(item) => {
            let entry = item
                .as_table_like_mut()
                .ok_or_else(|| invalid(&format!("[projects.{id}] is not a table")))?;
            if entry.get("repo").and_then(|v| v.as_str()) != Some(repo) {
                entry.insert("repo", value(repo));
                changed = true;
            }
        }
        None => {
            let mut t = Table::new();
            t.insert("repo", value(repo));
            t.insert("orchestrator", value("auto"));
            projects.insert(id, Item::Table(t));
            edit.project_added = true;
            changed = true;
        }
    }
    if !execs.is_empty() {
        let list = doc
            .entry("executors")
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| invalid("executors is not a list of [[executors]] tables"))?;
        for e in execs {
            let exists = list.iter().any(|t| {
                let field = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                field("name") == e.name && (field("project").is_empty() || field("project") == id)
            });
            if exists {
                edit.executors_kept.push(e.name.clone());
                continue;
            }
            let mut t = Table::new();
            t.insert("name", value(e.name.as_str()));
            t.insert("kind", value(e.kind.as_str()));
            t.insert("project", value(e.project.as_str()));
            t.insert("clone", value(e.clone.as_str()));
            t.insert("home", value(e.home.as_str()));
            t.insert("cli", value(e.cli.as_str()));
            t.insert("quota", value(e.quota));
            list.push(t);
            edit.executors_added.push(e.clone());
            changed = true;
        }
        if list.is_empty() {
            doc.remove("executors");
        }
    }
    if changed {
        edit.text = Some(doc.to_string());
    }
    Ok(edit)
}

/// The installations of `caster` from a marketplace, as the provider lists them.
fn installations(ctx: &Ctx, marketplace: &str) -> Result<Vec<PluginInfo>, CasterError> {
    Ok(ctx
        .providers
        .plugins
        .installed()?
        .into_iter()
        .filter(|p| p.name == PLUGIN_NAME && p.marketplace == marketplace)
        .collect())
}

/// The installation that serves this project, among `all`.
///
/// A project- or local-scope installation that names its project (`PluginInfo::project`) serves this project when
/// that is its root. One that names none (the list does not always say, fact A5 `PluginListProject`) is
/// attributed by the machine's setup records: an installation at a scope where another project's setup installed
/// the plugin is that project's, unless this project's own setup installed it too. A user-scope installation
/// serves every project. Of several candidates a stale one is preferred, so that a stale copy here is refreshed.
fn installed_here(
    all: &[PluginInfo],
    recs: &[(PathBuf, Record)],
    project: &str,
    root: &Path,
    version: &str,
) -> Option<PluginInfo> {
    let installs = |mine: bool| -> Vec<Scope> {
        recs.iter()
            .filter(|(_, r)| (r.project == project) == mine)
            .filter_map(|(_, r)| r.plugin.as_ref())
            .filter(|pr| pr.plugin.is_some())
            .map(|pr| pr.scope)
            .collect()
    };
    let (mine, others) = (installs(true), installs(false));
    let here: Vec<&PluginInfo> = all
        .iter()
        .filter(|p| {
            p.scope == Scope::User
                || match &p.project {
                    Some(dir) => caster_op::same_path(Path::new(dir), root),
                    None => mine.contains(&p.scope) || !others.contains(&p.scope),
                }
        })
        .collect();
    here.iter()
        .find(|p| p.version != version)
        .or_else(|| here.first())
        .map(|p| (*p).clone())
}

/// Whether another project's setup added the local marketplace and still stands (its record is not consumed by an
/// uninstall): then it is registered, and this setup does not add it again.
fn market_added_by_other(recs: &[(PathBuf, Record)], project: &str) -> bool {
    recs.iter().any(|(_, r)| {
        r.project != project
            && r.plugin
                .as_ref()
                .is_some_and(|pr| pr.marketplace.as_deref() == Some(LOCAL_MARKETPLACE))
    })
}

/// `caster setup`.
pub(crate) fn run(ctx: &Ctx, input: SetupInput) -> Result<SetupOutput, CasterError> {
    let p = ctx.project()?.clone();
    let mut out = SetupOutput::default();
    out.plugin_mode = mode_word(input.plugin).to_string();
    out.ops_dir = fwd(&p.ops_dir);
    let user_file = user_config_file(ctx)?;
    out.user_config = fwd(&user_file);

    let journal = machine_journal(&ctx.user);
    let records = record::dir_of(&journal);
    let recs = record::read_all(&records, "setup");
    let txn = Txn::begin(&journal, "setup")?
        .with_git_env(crate::paths::git_env(&ctx.env))
        .confine(&p.main_root);
    let mut plan = Plan::new(txn);

    // The user config entries: the project's, and the executors' of `--executor`.
    let execs = executor_entries(&p, &input.executors)?;
    let before = std::fs::read_to_string(&user_file).unwrap_or_default();
    let repo = fwd(&p.main_root);
    let edit = user_config_edit(&before, &p.id, &repo, &execs)?;
    let entry_added = edit.project_added;
    if let Some(text) = &edit.text {
        plan.file(user_file.clone(), text.clone().into_bytes(), WriteMode::Replace, false);
    }
    for name in &edit.executors_kept {
        let mut s = caster_contracts::adopt::TxnStep::default();
        s.path = fwd(&user_file);
        s.action = TxnAction::Replace;
        s.diff = format!(
            "refused: [[executors]] {name} for project {} is already in the user config; kept as it is\n",
            p.id
        );
        plan.refused.push(s);
    }

    // The local marketplace.
    let market = marketplace_dir(&ctx.user);
    let exe = caster_exe()?;
    let moved =
        input.plugin == PluginMode::Local && materialised_command(&market).is_some_and(|c| c != exe.to_string_lossy());
    if input.plugin == PluginMode::Local {
        let files = materialise(&exe)?;
        let wanted: Vec<PathBuf> = files.iter().map(|(rel, _)| join_rel(&market, rel)).collect();
        for (path, (_, bytes)) in wanted.iter().zip(files) {
            plan.file(path.clone(), bytes, WriteMode::Replace, false);
        }
        for stale in stale_files(&market, &wanted) {
            plan.txn.delete(&stale);
            plan.planned.push(init::Planned {
                path: stale,
                action: TxnAction::Delete,
                created: false,
                blocks: Vec::new(),
                key: None,
            });
        }
    }

    // The economy profile, at project scope.
    if input.economy {
        let t = init::template_ctx("generic", &p.config, false)?
            .with("auto_compact_window", json!(ECONOMY_AUTO_COMPACT_WINDOW));
        let fragment = init::settings_fragment(&t)?;
        let env_only = json!({"env": fragment.get("env").cloned().unwrap_or_else(|| json!({}))});
        plan.json(join_rel(&p.main_root, SETTINGS_FILE), &env_only, SETTINGS_FILE);
    }

    out.plan = plan.plan(None);
    let version = plugin_version();
    let market_name = match input.plugin {
        PluginMode::Local => LOCAL_MARKETPLACE,
        PluginMode::Github => GITHUB_MARKETPLACE,
        _ => "",
    };
    let current = if market_name.is_empty() {
        None
    } else {
        installed_here(&installations(ctx, market_name)?, &recs, &p.id, &p.main_root, &version)
    };
    let plugin_needed = match input.plugin {
        PluginMode::Local => current.as_ref().is_none_or(|c| c.version != version || !c.enabled) || moved,
        PluginMode::Github => true,
        _ => false,
    };
    out.plugin = current.clone();
    let has_changes = !out.plan.steps.iter().all(ui::is_refused);
    if ctx.opts.plan || (!has_changes && !plugin_needed) {
        return Ok(out);
    }
    if !ctx.opts.yes {
        let question = if has_changes {
            "Apply these changes and set up the plugin?"
        } else {
            "Set up the plugin?"
        };
        let mut shown = out.plan.clone();
        if !has_changes {
            shown.steps.clear();
        }
        if !(ui::interactive(ctx) && confirm_any(ctx, &shown, question)) {
            return Ok(out);
        }
    }

    let mut rec = Record {
        v: RECORD_VERSION,
        label: "setup".into(),
        created: Some(ctx.now()),
        project: p.id.clone(),
        root: p.main_root.to_string_lossy().into_owned(),
        ..Record::default()
    };
    let Plan { txn, planned, .. } = plan;
    if has_changes {
        let id = txn.id().to_string();
        let result = txn.apply()?;
        let mut steps: Vec<RecStep> = applied_steps(&planned, &result);
        for s in &mut steps {
            if Path::new(&s.path) == user_file.as_path() {
                if entry_added {
                    s.project_entry = Some(p.id.clone());
                    s.project_repo = Some(repo.clone());
                }
                s.executors = edit.executors_added.clone();
            }
        }
        rec.id = id.clone();
        rec.txn = Some(id.clone());
        rec.steps = steps;
        // Recorded before any plugin call, so `uninstall --scope machine` finds the files even if one fails.
        record::write(&records, &rec)?;
        ledger_txn(ctx, &p.ops_dir, "setup", "setup", &id, TxnOutcome::Applied);
        out.result = Some(result);
    } else {
        rec.id = record::stamp_id(ctx.now());
    }
    std::fs::create_dir_all(&p.ops_dir).map_err(|e| {
        CasterError::new(
            ErrorCode::Io,
            format!("cannot create {}: {}", p.ops_dir.display(), e.kind()),
        )
    })?;

    if plugin_needed {
        // Only what this setup added is recorded (a marketplace, a fresh install), as soon as each call succeeds:
        // an update or a reinstall changes a plugin that was there before.
        let mut added = None;
        let done = match input.plugin {
            PluginMode::Local => {
                let target = LocalTarget {
                    market: &market,
                    version: &version,
                    moved,
                    add_market: !market_added_by_other(&recs, &p.id),
                };
                setup_local(ctx, &p, &target, current.as_ref(), &mut added)
            }
            PluginMode::Github => setup_github(ctx, &p, current.as_ref(), &mut added),
            _ => Ok(()),
        };
        if added
            .as_ref()
            .is_some_and(|a| a.marketplace.is_some() || a.plugin.is_some())
        {
            rec.plugin = added;
            record::write(&records, &rec)?;
        }
        done?;
        let mut now_recs = recs;
        now_recs.push((PathBuf::new(), rec));
        out.plugin = installed_here(
            &installations(ctx, market_name)?,
            &now_recs,
            &p.id,
            &p.main_root,
            &version,
        );
    }
    Ok(out)
}

/// A `y` on the terminal; the plan may be empty when only plugin calls remain.
fn confirm_any(ctx: &Ctx, plan: &caster_contracts::adopt::TxnPlan, question: &str) -> bool {
    if !plan.steps.is_empty() {
        return ui::confirmed(ctx, plan, question);
    }
    ui::yes(question)
}

/// Files under the marketplace dir that the new materialisation does not write.
fn stale_files(market: &Path, wanted: &[PathBuf]) -> Vec<PathBuf> {
    if !market.is_dir() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(market)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| !wanted.iter().any(|w| w == p))
        .collect();
    out.sort();
    out
}

/// The record of a plugin addition, filled as each call succeeds.
fn plugin_rec(mode: &str, scope: Scope, p: &ProjectHandle) -> PluginRec {
    PluginRec {
        mode: mode.into(),
        marketplace: None,
        plugin: None,
        scope,
        cwd: p.main_root.to_string_lossy().into_owned(),
    }
}

/// Where the local plugin comes from and what to do about it.
struct LocalTarget<'a> {
    /// The materialised marketplace dir.
    market: &'a Path,
    /// `<crate version>+<sha8>`.
    version: &'a str,
    /// The binary moved: the materialised commands name another path.
    moved: bool,
    /// No other project's setup added the marketplace.
    add_market: bool,
}

/// The local plugin: add the marketplace (unless another project's setup did) and install at local scope in the
/// project, or update and, when the installed copy still differs, reinstall (fact V17's fallback). An installation
/// that is disabled (its project's local settings were lost, for example a folder deleted and made again at the same
/// path) is reinstalled, which enables it: doctor PLG001's fix is `caster setup --yes`. What it adds goes into
/// `added`.
fn setup_local(
    ctx: &Ctx,
    p: &ProjectHandle,
    t: &LocalTarget<'_>,
    current: Option<&PluginInfo>,
    added: &mut Option<PluginRec>,
) -> Result<(), CasterError> {
    let plugins = &ctx.providers.plugins;
    let id = plugin_id(LOCAL_MARKETPLACE);
    match current {
        None => {
            let rec = added.insert(plugin_rec("local", Scope::Local, p));
            if t.add_market {
                plugins.marketplace_add(&t.market.to_string_lossy(), Scope::User)?;
                rec.marketplace = Some(LOCAL_MARKETPLACE.into());
            }
            plugins.install(&id, Scope::Local, &p.main_root)?;
            rec.plugin = Some(id);
            Ok(())
        }
        Some(c) => {
            let disabled = !c.enabled;
            if t.moved || disabled || c.version != t.version {
                if !t.moved && c.version != t.version {
                    plugins.update(&id)?;
                }
                let now = installations(ctx, LOCAL_MARKETPLACE)?;
                let still = now.iter().find(|n| n.scope == c.scope);
                if t.moved || disabled || still.is_none_or(|n| n.version != t.version) {
                    plugins.uninstall(&id, c.scope, &p.main_root)?;
                    plugins.install(&id, c.scope, &p.main_root)?;
                }
            }
            Ok(())
        }
    }
}

/// The GitHub plugin at project scope: add the marketplace and install, or update an installed copy. What it adds
/// goes into `added`.
fn setup_github(
    ctx: &Ctx,
    p: &ProjectHandle,
    current: Option<&PluginInfo>,
    added: &mut Option<PluginRec>,
) -> Result<(), CasterError> {
    let plugins = &ctx.providers.plugins;
    let id = plugin_id(GITHUB_MARKETPLACE);
    match current {
        None => {
            let rec = added.insert(plugin_rec("github", Scope::Project, p));
            plugins.marketplace_add(GITHUB_SOURCE, Scope::Project)?;
            rec.marketplace = Some(GITHUB_MARKETPLACE.into());
            plugins.install(&id, Scope::Project, &p.main_root)?;
            rec.plugin = Some(id);
            Ok(())
        }
        Some(_) => plugins.update(&id),
    }
}

/// The JSON value of a materialised manifest field, for the tests and doctor-style checks.
pub fn materialised_version(market: &Path) -> Option<String> {
    let bytes = std::fs::read(market.join(".claude-plugin").join("marketplace.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    v.pointer("/plugins/0/version")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(scope: Scope, project: Option<&str>, version: &str) -> PluginInfo {
        let mut p = PluginInfo::default();
        p.name = "caster".into();
        p.marketplace = "caster-local".into();
        p.version = version.into();
        p.scope = scope;
        p.project = project.map(String::from);
        p
    }

    #[test]
    fn adopt_installed_here_reads_the_project_the_list_names() {
        let root = std::env::temp_dir().join("caster-here");
        let other = std::env::temp_dir().join("caster-elsewhere");
        let all = [
            install(Scope::Project, Some(&other.to_string_lossy()), "1"),
            install(Scope::Project, Some(&root.to_string_lossy()), "2"),
        ];
        let here = installed_here(&all, &[], "p", &root, "2").unwrap();
        assert_eq!(
            here.version, "2",
            "the installation of this project's root, not the other's"
        );
        assert!(
            installed_here(&all[..1], &[], "p", &root, "1").is_none(),
            "another project's installation"
        );
        // One that names no project falls back to the records: with none, it is this project's.
        let unnamed = [install(Scope::Local, None, "3")];
        assert!(installed_here(&unnamed, &[], "p", &root, "3").is_some());
    }
}
