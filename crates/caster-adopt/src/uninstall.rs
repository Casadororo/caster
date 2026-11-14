//! `caster uninstall`: remove exactly what `init` (`--scope project`) or `setup` (`--scope machine`) added, as
//! one journaled transaction (architecture §16).
//!
//! It works from the records `init` and `setup` wrote ([`crate::record`]), never from guesses:
//!
//! - a file init created is deleted while it still holds what init wrote; one changed since is left in place and
//!   the plan says so;
//! - a managed block init merged into a file is removed, and only the block;
//! - a JSON settings entry is removed only while it is still present and unchanged (`fsx::json_unmerge`); a
//!   settings file init created and that holds nothing else is deleted, so init then uninstall leaves the
//!   settings byte-identical;
//! - a git config key goes back to its earlier value while it still holds the value init set;
//! - the user config's `[projects.<id>]` entry, the plugin installation and the plugin calls setup made go with
//!   `--scope machine`; the materialised marketplace (its files and its registration) stays while another
//!   project on this machine still uses it, and the last project out takes it along, whichever setup added it.
//!
//! The records it consumed move to `adopt/uninstalled/<txn>/`, with the git config keys it unset, so `caster
//! rollback <txn>` of the uninstall brings the records back with the files and sets those keys again.
//!
//! A transaction cannot journal a key unset yet (CR `caster-io::fsx::Txn::git_config_unset`), so a project
//! uninstall unsets its keys and moves its records after the transaction. It writes both down first, marked
//! pending ([`record::Unsets`]): an uninstall cut in between is finished by the next `uninstall`, and `init`
//! refuses until then, so a stale `core.hooksPath` never outlives the hooks it pointed at unnoticed.

use crate::init::{self, Plan, ledger_txn};
use crate::paths::{self, git_env, lenient_project, machine_journal, project_journal, user_config_file};
use crate::plugin::LOCAL_MARKETPLACE;
use crate::record::{self, Record};
use crate::ui;
use caster_contracts::adopt::{TxnAction, TxnResult, TxnState, TxnStep, UninstallOutput};
use caster_contracts::input::{UninstallInput, UninstallScope};
use caster_contracts::ledger::TxnOutcome;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::{Txn, WriteMode, json_unmerge, remove_managed_block, sha256_hex};
use caster_io::opsfs;
use caster_op::Ctx;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What happens to one file.
#[derive(Debug, Default)]
struct FileFate {
    created: bool,
    /// Its content as the removals leave it; `None` deletes it.
    content: Option<Vec<u8>>,
    original: Option<Vec<u8>>,
    /// Why it stays as it is.
    kept: Option<String>,
    json: bool,
    /// The user config: what is left is only `schema = 1`.
    user_config: bool,
}

fn refused(path: &str, action: TxnAction, why: &str) -> TxnStep {
    let mut s = TxnStep::default();
    s.path = path.to_string();
    s.action = action;
    s.diff = format!("refused: {why}\n");
    s
}

/// Whether a file's remaining content holds nothing: blank text, an empty JSON object, or a user config with
/// nothing but its schema.
fn is_empty_rest(f: &FileFate, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    if text.trim().is_empty() {
        return true;
    }
    if f.json {
        return serde_json::from_str::<Value>(&text).is_ok_and(|v| v.as_object().is_some_and(|o| o.is_empty()));
    }
    if f.user_config {
        return text
            .parse::<toml::Table>()
            .is_ok_and(|t| t.keys().all(|k| k == "schema"));
    }
    false
}

/// Plans the removals of a set of records into `plan`. `skip` decides which recorded paths stay (the marketplace
/// while other projects use it). Returns the git config keys to unset after the transaction, with the value each
/// holds.
fn plan_removals(
    ctx: &Ctx,
    recs: &[(PathBuf, Record)],
    plan: &mut Plan,
    shown_root: Option<&Path>,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<Vec<(PathBuf, String, String)>, CasterError> {
    let shown = |p: &Path| match shown_root {
        Some(r) => paths::rel(r, p),
        None => paths::fwd(p),
    };
    let mut files: BTreeMap<PathBuf, FileFate> = BTreeMap::new();
    let mut order: Vec<PathBuf> = Vec::new();
    let mut unsets = Vec::new();
    let mut git_done: Vec<(PathBuf, String)> = Vec::new();
    for (_, rec) in recs {
        for step in rec.steps.iter().rev() {
            let path = PathBuf::from(&step.path);
            if step.action == TxnAction::GitConfig {
                let (Some(key), Some(new)) = (&step.key, &step.new) else {
                    continue;
                };
                if git_done.iter().any(|(p, k)| p == &path && k == key) {
                    continue;
                }
                git_done.push((path.clone(), key.clone()));
                let cur = paths::config_get(&ctx.env, &path, key)?;
                if cur.as_deref() != Some(new.as_str()) {
                    plan.refused.push(refused(
                        &shown(&path),
                        TxnAction::GitConfig,
                        &format!("git config {key} changed since it was set; left as it is"),
                    ));
                    continue;
                }
                match &step.old {
                    Some(old) => {
                        plan.git_config(ctx, &path, key, old)?;
                    }
                    None => unsets.push((path.clone(), key.clone(), new.clone())),
                }
                continue;
            }
            if step.action == TxnAction::Delete || skip(&path) {
                continue;
            }
            let f = files.entry(path.clone()).or_insert_with(|| {
                order.push(path.clone());
                let original = std::fs::read(&path).ok();
                FileFate {
                    content: original.clone(),
                    original,
                    ..FileFate::default()
                }
            });
            f.created |= step.created;
            if f.kept.is_some() {
                continue;
            }
            let Some(cur) = f.content.clone() else {
                continue;
            };
            if step.project_entry.is_some() {
                f.user_config = true;
                let id = step.project_entry.clone().unwrap_or_default();
                match remove_project_entry(&cur, &id, step.project_repo.as_deref()) {
                    Some(next) => f.content = Some(next),
                    None => f.kept = Some(format!("[projects.{id}] changed since setup; left in place")),
                }
                continue;
            }
            match step.action {
                TxnAction::Merge => {
                    let mut text = String::from_utf8_lossy(&cur).into_owned();
                    // Last block first: each one then sits at the end and takes its separating blank line along.
                    for (name, comment) in step.blocks.iter().rev() {
                        text = remove_managed_block(&text, name, comment);
                    }
                    f.content = Some(text.into_bytes());
                }
                TxnAction::JsonMerge => {
                    f.json = true;
                    let text = String::from_utf8_lossy(&cur).into_owned();
                    match json_unmerge(&text, &step.json_edits) {
                        Ok(next) => f.content = Some(next.into_bytes()),
                        Err(e) => f.kept = Some(e.message),
                    }
                }
                _ => {
                    if step.after_sha256.as_deref() == Some(sha256_hex(&cur).as_str()) {
                        f.content = None;
                    } else {
                        f.kept = Some("changed since it was written; left in place".into());
                    }
                }
            }
        }
    }
    for path in order {
        let f = &files[&path];
        if let Some(why) = &f.kept {
            plan.refused.push(refused(&shown(&path), TxnAction::Delete, why));
            continue;
        }
        let delete = match &f.content {
            None => true,
            Some(bytes) => f.created && is_empty_rest(f, bytes),
        };
        if delete {
            if f.original.is_some() {
                plan.txn.delete(&path);
                plan.planned.push(init::Planned {
                    path,
                    action: TxnAction::Delete,
                    created: false,
                    blocks: Vec::new(),
                    key: None,
                });
            }
        } else if let Some(bytes) = &f.content
            && f.original.as_deref() != Some(bytes.as_slice())
        {
            plan.file(path, bytes.clone(), WriteMode::Replace, false);
        }
    }
    Ok(unsets)
}

/// The user config without `[projects.<id>]`, when its `repo` is still the one setup wrote.
fn remove_project_entry(bytes: &[u8], id: &str, repo: Option<&str>) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(bytes);
    let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
    let projects = doc.get_mut("projects").and_then(|p| p.as_table_like_mut());
    let Some(projects) = projects else {
        return Some(bytes.to_vec());
    };
    match projects.get(id) {
        None => return Some(bytes.to_vec()),
        Some(entry) => {
            let now = entry.get("repo").and_then(|v| v.as_str());
            if repo.is_some() && now != repo {
                return None;
            }
        }
    }
    projects.remove(id);
    if projects.is_empty() {
        doc.remove("projects");
    }
    Some(doc.to_string().into_bytes())
}

/// Removes the directories a deletion left empty, up to (not including) `stop`.
fn prune_dirs(deleted: &[PathBuf], stop: &Path) {
    for path in deleted {
        let mut dir = path.parent();
        while let Some(d) = dir {
            if d == stop || !d.starts_with(stop) || std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
}

/// Every file under the marketplace dir, sorted.
fn market_files(market: &Path) -> Vec<PathBuf> {
    if !market.is_dir() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(market)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    out.sort();
    out
}

/// Moves consumed records under `adopt/uninstalled/<txn>/`.
fn stash_records(recs: &[(PathBuf, Record)], dir: &Path, txn: &str) -> Result<(), CasterError> {
    let stash = dir.join("uninstalled").join(txn);
    for (path, _) in recs {
        let Some(name) = path.file_name() else {
            continue;
        };
        std::fs::create_dir_all(&stash).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot create {}: {}", stash.display(), e.kind()),
            )
        })?;
        std::fs::rename(path, stash.join(name))
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot move {}: {}", path.display(), e.kind())))?;
    }
    Ok(())
}

/// `caster uninstall`.
pub(crate) fn run(ctx: &Ctx, input: UninstallInput) -> Result<UninstallOutput, CasterError> {
    match input.scope {
        UninstallScope::Machine => machine(ctx),
        _ => project(ctx),
    }
}

fn project(ctx: &Ctx) -> Result<UninstallOutput, CasterError> {
    let (root, _id, ops) = lenient_project(ctx).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigMissing,
            "not inside a caster project (no caster.toml found)",
        )
    })?;
    let journal = project_journal(&ops);
    let dir = record::dir_of(&journal);
    // An earlier uninstall cut short after its transaction is finished first: the owner confirmed it then.
    let (finished, finished_result) = finish_pending(ctx, &ops, &root)?;
    let recs = record::read_all(&dir, "init");
    let txn = Txn::begin(&journal, "uninstall")?.with_git_env(git_env(&ctx.env));
    let mut plan = Plan::new(txn);
    let unsets = plan_removals(ctx, &recs, &mut plan, Some(&root), &|_| false)?;
    let mut shown = plan.plan(Some(&root));
    for (file, key, _) in &unsets {
        shown.steps.push(unset_step(&paths::rel(&root, file), key));
    }
    let go = !recs.is_empty() && ui::confirmed(ctx, &shown, "Remove these?");
    let mut out = UninstallOutput::default();
    out.scope = "project".into();
    out.plan = shown;
    // Under `--plan` the cut uninstall's records are still in place, so its keys would show twice.
    out.plan.steps.retain(|s| !finished.contains(s));
    out.plan.steps.splice(0..0, finished);
    out.result = finished_result;
    if !go {
        return Ok(out);
    }
    let deleted: Vec<PathBuf> = plan
        .planned
        .iter()
        .filter(|p| p.action == TxnAction::Delete)
        .map(|p| p.path.clone())
        .collect();
    let id = plan.txn.id().to_string();
    let Plan { txn, .. } = plan;
    let stash = record::stash_dir(&dir, &id);
    let mut intent = record::Unsets {
        pending: true,
        keys: unsets
            .iter()
            .map(|(file, key, value)| record::Unset {
                file: file.to_string_lossy().into_owned(),
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
        records: recs
            .iter()
            .filter_map(|(p, _)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect(),
    };
    let result = {
        let _lock = opsfs::lock(&ops)?;
        // CR: caster-io::fsx::Txn::git_config_unset — the keys are unset after the transaction, so what follows
        // it is written down before it applies: an uninstall cut in between is finished by the next one.
        record::write_unsets(&stash, &intent)?;
        // Applied even when only unsets remain, so the uninstall has a journal that `rollback` finds.
        let mut result = match txn.apply() {
            Ok(r) => r,
            Err(e) => {
                // The transaction undid itself: there is nothing to finish.
                let _ = record::remove_unsets(&stash);
                prune_stash(&stash);
                return Err(e);
            }
        };
        for file in complete(ctx, &dir, &stash, &mut intent).map_err(|e| cut_error(e, &id))? {
            if !result.applied.contains(&file) {
                result.applied.push(file);
            }
        }
        prune_dirs(&deleted, &root);
        result
    };
    ledger_txn(ctx, &ops, "uninstall", "uninstall", &id, TxnOutcome::Applied);
    out.result = Some(result);
    Ok(out)
}

/// The uninstalls of a journal that were cut short (see [`record::Unsets`]), each with whether its transaction
/// applied.
fn cut_short(journal: &Path) -> Vec<(String, PathBuf, record::Unsets, bool)> {
    let pending = record::pending(&record::dir_of(journal));
    if pending.is_empty() {
        return Vec::new();
    }
    let applied: Vec<String> = Txn::list(journal)
        .into_iter()
        .filter(|t| t.state == TxnState::Applied)
        .map(|t| t.id)
        .collect();
    pending
        .into_iter()
        .map(|(txn, stash, u)| {
            let done = applied.contains(&txn);
            (txn, stash, u, done)
        })
        .collect()
}

/// An uninstall of this ops dir that applied its transaction but did not finish the steps after it, if any.
fn unfinished(ops: &Path) -> Option<String> {
    cut_short(&project_journal(ops))
        .into_iter()
        .find(|(.., applied)| *applied)
        .map(|(txn, ..)| txn)
}

/// Before `init` plans: an uninstall of this repository cut short after its transaction (in `ops`, or in the ops
/// dir the repository resolves to) is finished, as the owner confirmed it then. Otherwise its pending unset of
/// `core.hooksPath` would later remove the key this `init` relies on. Under `--plan`, which writes nothing, it
/// refuses instead.
pub(crate) fn finish_before_init(ctx: &Ctx, ops: &Path, root: &Path) -> Result<(), CasterError> {
    let mut dirs = vec![ops.to_path_buf()];
    if let Some((_, _, other)) = lenient_project(ctx)
        && !dirs.contains(&other)
    {
        dirs.push(other);
    }
    for ops in dirs {
        let Some(txn) = unfinished(&ops) else {
            continue;
        };
        if ctx.opts.plan {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!(
                    "uninstall {txn} was cut short before it unset its git config keys; `caster uninstall` or \
                     `caster init` without --plan finishes it"
                ),
            )
            .with_run("caster uninstall"));
        }
        finish_pending(ctx, &ops, root)?;
    }
    Ok(())
}

/// Finishes the uninstalls of a project that were cut short. One whose transaction applied gets the steps after
/// it ([`complete`]); one whose transaction never applied changed nothing else, so only its note goes. Returns a
/// plan step per git config key it unsets and, when it finished one, that uninstall's result. Under `--plan` it
/// only shows the keys.
fn finish_pending(ctx: &Ctx, ops: &Path, root: &Path) -> Result<(Vec<TxnStep>, Option<TxnResult>), CasterError> {
    let journal = project_journal(ops);
    if cut_short(&journal).is_empty() {
        return Ok((Vec::new(), None));
    }
    let _lock = if ctx.opts.plan { None } else { Some(opsfs::lock(ops)?) };
    let dir = record::dir_of(&journal);
    let mut steps = Vec::new();
    let mut result = None;
    for (txn, stash, mut intent, applied) in cut_short(&journal) {
        if !applied {
            if !ctx.opts.plan {
                record::remove_unsets(&stash)?;
                prune_stash(&stash);
            }
            continue;
        }
        for u in &intent.keys {
            let file = Path::new(&u.file);
            if paths::config_get(&ctx.env, file, &u.key)?.as_deref() == Some(u.value.as_str()) {
                steps.push(unset_step(&paths::rel(root, file), &u.key));
            }
        }
        if ctx.opts.plan {
            continue;
        }
        let mut r = TxnResult::default();
        r.applied = complete(ctx, &dir, &stash, &mut intent).map_err(|e| cut_error(e, &txn))?;
        r.journal = journal.join(&txn).to_string_lossy().into_owned();
        r.id = txn;
        result = Some(r);
    }
    Ok((steps, result))
}

/// What an uninstall does after its transaction applied: each git config key is unset while it still holds the
/// value init set, the consumed records move into the stash, and the note is marked done. Each step can run
/// again, so an uninstall cut short finishes by running this once more. Returns the config files it changed.
fn complete(ctx: &Ctx, dir: &Path, stash: &Path, intent: &mut record::Unsets) -> Result<Vec<String>, CasterError> {
    let mut changed: Vec<String> = Vec::new();
    for u in &intent.keys {
        let file = Path::new(&u.file);
        if paths::config_get(&ctx.env, file, &u.key)?.as_deref() == Some(u.value.as_str()) {
            paths::config_unset(&ctx.env, file, &u.key)?;
            if !changed.contains(&u.file) {
                changed.push(u.file.clone());
            }
        }
    }
    for name in &intent.records {
        // A plain file name of the records dir, nothing else.
        if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name.as_str()) {
            continue;
        }
        let from = dir.join(name);
        if from.is_file() {
            std::fs::create_dir_all(stash).map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot create {}: {}", stash.display(), e.kind()),
                )
            })?;
            std::fs::rename(&from, stash.join(name)).map_err(|e| {
                CasterError::new(ErrorCode::Io, format!("cannot move {}: {}", from.display(), e.kind()))
            })?;
        }
    }
    intent.pending = false;
    record::write_unsets(stash, intent)?;
    Ok(changed)
}

/// The error of an uninstall whose transaction applied but whose later steps failed.
fn cut_error(e: CasterError, txn: &str) -> CasterError {
    CasterError::new(
        e.code,
        format!(
            "uninstall {txn} removed its files but did not finish (git config keys or records): {}",
            e.message
        ),
    )
    .with_run("caster uninstall")
}

/// Removes an uninstall's stash dir, and `uninstalled/`, when nothing is left in them.
fn prune_stash(stash: &Path) {
    if std::fs::remove_dir(stash).is_ok()
        && let Some(parent) = stash.parent()
    {
        let _ = std::fs::remove_dir(parent);
    }
}

/// A plan step for a git config key unset after the transaction.
fn unset_step(shown: &str, key: &str) -> TxnStep {
    let mut s = TxnStep::default();
    s.path = shown.to_string();
    s.action = TxnAction::GitConfig;
    s.diff = format!("--- a/{shown}\n+++ b/{shown}\n@@ {key} @@\n-{key}\n");
    s
}

fn machine(ctx: &Ctx) -> Result<UninstallOutput, CasterError> {
    let (_root, id, ops) = lenient_project(ctx).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigMissing,
            "not inside a caster project (no caster.toml found)",
        )
    })?;
    let journal = machine_journal(&ctx.user);
    let dir = record::dir_of(&journal);
    let (recs, other_recs): (Vec<_>, Vec<_>) = record::read_all(&dir, "setup")
        .into_iter()
        .partition(|(_, r)| r.project == id);
    // Other projects set up on this machine keep the shared marketplace: its files and its registration.
    let user_file = user_config_file(ctx).ok();
    let others = user_file
        .as_deref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("projects").and_then(|p| p.as_table()).cloned())
        .map(|p| p.keys().filter(|k| **k != id).count())
        .unwrap_or(0);
    let market = paths::marketplace_dir(&ctx.user);
    let keep_market = others > 0 || !other_recs.is_empty();
    let txn = Txn::begin(&journal, "uninstall")?.with_git_env(git_env(&ctx.env));
    let mut plan = Plan::new(txn);
    // The marketplace's files are handled whole below, whoever wrote each one.
    let skip = |p: &Path| p.starts_with(&market);
    let unsets = plan_removals(ctx, &recs, &mut plan, None, &skip)?;
    // The last project out takes the whole materialised marketplace along: caster generated every file in it.
    let used_market = recs.iter().any(|(_, r)| {
        r.plugin.as_ref().is_some_and(|pr| pr.mode == "local")
            || r.steps.iter().any(|s| Path::new(&s.path).starts_with(&market))
    });
    if !keep_market && !recs.is_empty() {
        for file in market_files(&market) {
            plan.txn.delete(&file);
            plan.planned.push(init::Planned {
                path: file,
                action: TxnAction::Delete,
                created: false,
                blocks: Vec::new(),
                key: None,
            });
        }
    }
    let mut out = UninstallOutput::default();
    out.scope = "machine".into();
    out.plan = plan.plan(None);
    let has_plugin = recs.iter().any(|(_, r)| r.plugin.is_some());
    if recs.is_empty() || ctx.opts.plan {
        return Ok(out);
    }
    let has_changes = !out.plan.steps.iter().all(ui::is_refused);
    if !ctx.opts.yes {
        if !ui::interactive(ctx) {
            return Ok(out);
        }
        let ok = if has_changes {
            ui::confirmed(ctx, &out.plan, "Remove these and the plugin?")
        } else {
            has_plugin && ui::yes("Remove the plugin?")
        };
        if !ok {
            return Ok(out);
        }
    }
    let deleted: Vec<PathBuf> = plan
        .planned
        .iter()
        .filter(|p| p.action == TxnAction::Delete)
        .map(|p| p.path.clone())
        .collect();
    let id_txn = plan.txn.id().to_string();
    let Plan { txn, .. } = plan;
    let result = if txn.is_empty() || !has_changes {
        None
    } else {
        Some(txn.apply()?)
    };
    // `setup` sets no git config key, so this is empty today; a machine uninstall cut short is finished by running
    // it again, since its records move last (after the plugin calls).
    for (file, key, _) in &unsets {
        paths::config_unset(&ctx.env, file, key)?;
    }
    prune_dirs(&deleted, &market);
    if !keep_market && market.is_dir() && std::fs::read_dir(&market).is_ok_and(|mut d| d.next().is_none()) {
        let _ = std::fs::remove_dir(&market);
    }
    // The plugin calls setup made, undone.
    let installed = ctx.providers.plugins.installed()?;
    let mut done: Vec<String> = Vec::new();
    for (_, rec) in &recs {
        let Some(pr) = &rec.plugin else {
            continue;
        };
        if let Some(plugin) = pr.plugin.as_ref().filter(|p| !done.contains(p)) {
            done.push(plugin.clone());
            let (name, market_name) = plugin.split_once('@').unwrap_or((plugin.as_str(), ""));
            if installed.iter().any(|p| p.name == name && p.marketplace == market_name) {
                let cwd = if pr.cwd.is_empty() {
                    ctx.cwd.clone()
                } else {
                    PathBuf::from(&pr.cwd)
                };
                ctx.providers.plugins.uninstall(plugin, pr.scope, &cwd)?;
            }
        }
        if let Some(m) = pr.marketplace.as_ref().filter(|m| !done.contains(m)) {
            done.push(m.clone());
            let shared = m == LOCAL_MARKETPLACE && keep_market;
            if !shared {
                ctx.providers.plugins.marketplace_remove(m)?;
            }
        }
    }
    // Another project's setup added the local marketplace, and that project is gone: its registration goes with
    // the last project that used it. Best effort, since nothing here recorded adding it.
    if !keep_market && used_market && !done.iter().any(|m| m == LOCAL_MARKETPLACE) {
        let _ = ctx.providers.plugins.marketplace_remove(LOCAL_MARKETPLACE);
    }
    stash_records(&recs, &dir, &id_txn)?;
    ledger_txn(ctx, &ops, "uninstall", "uninstall", &id_txn, TxnOutcome::Applied);
    out.result = result;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_remove_project_entry_only_when_unchanged() {
        let text =
            b"schema = 1\n\n[projects.a]\nrepo = \"/r\"\norchestrator = \"auto\"\n\n[projects.b]\nrepo = \"/s\"\n";
        let out = remove_project_entry(text, "a", Some("/r")).unwrap();
        let t: toml::Table = String::from_utf8(out).unwrap().parse().unwrap();
        assert!(t["projects"].get("a").is_none());
        assert!(t["projects"].get("b").is_some());
        assert!(remove_project_entry(text, "a", Some("/elsewhere")).is_none());
        let only = b"schema = 1\n\n[projects.a]\nrepo = \"/r\"\n";
        let rest = remove_project_entry(only, "a", Some("/r")).unwrap();
        let f = FileFate {
            user_config: true,
            ..FileFate::default()
        };
        assert!(is_empty_rest(&f, &rest), "{}", String::from_utf8_lossy(&rest));
    }
}
