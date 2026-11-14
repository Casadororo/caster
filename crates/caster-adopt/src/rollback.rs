//! `caster rollback <TXN>` and `rollback --list`: restore a journaled transaction byte for byte, git config keys
//! included (architecture §7.4, §16).
//!
//! The project's transactions are journaled in `<ops>/txn/`, the machine's in `<data_local_dir>/caster/txn/`; an
//! ID is looked up in the project first. Rolling back an `init` also drops its record, so `uninstall` no longer
//! tries to remove what is gone; rolling back a `setup` keeps the record of its plugin calls (the journal
//! restores files, not plugin installs); rolling back an `uninstall` brings back the records it consumed and sets
//! again the git config keys it unset.

use crate::init::ledger_txn;
use crate::paths::{self, git_env, lenient_project, machine_journal, project_journal};
use crate::record;
use crate::ui;
use caster_contracts::adopt::{RollbackOutput, TxnSummary};
use caster_contracts::input::RollbackInput;
use caster_contracts::ledger::TxnOutcome;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::Txn;
use caster_io::opsfs;
use caster_op::Ctx;
use std::path::{Path, PathBuf};

/// The journal roots to search, project first.
fn roots(ctx: &Ctx) -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut out = Vec::new();
    if let Some((_, _, ops)) = lenient_project(ctx) {
        out.push((project_journal(&ops), Some(ops)));
    }
    out.push((machine_journal(&ctx.user), None));
    out
}

/// A transaction ID as journals name them; anything else is no transaction.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// After a rollback: the records that described the transaction no longer hold. An uninstall's consumed records
/// come back, and the git config keys it unset outside its transaction are set again while still unset.
fn fix_records(ctx: &Ctx, journal: &Path, txn: &str) -> Result<(), CasterError> {
    let dir = record::dir_of(journal);
    if let Some((path, mut rec)) = record::find_txn(&dir, txn) {
        if rec.plugin.is_some() {
            rec.steps.clear();
            rec.txn = None;
            record::write(&dir, &rec)?;
        } else {
            record::remove(&path)?;
        }
    }
    let stash = record::stash_dir(&dir, txn);
    for u in record::read_unsets(&stash).keys {
        let file = Path::new(&u.file);
        if paths::config_get(&ctx.env, file, &u.key)?.is_none() {
            paths::config_set(&ctx.env, file, &u.key, &u.value)?;
        }
    }
    record::remove_unsets(&stash)?;
    if let Ok(rd) = std::fs::read_dir(&stash) {
        for e in rd.filter_map(Result::ok) {
            let _ = std::fs::rename(e.path(), dir.join(e.file_name()));
        }
        let _ = std::fs::remove_dir(&stash);
    }
    Ok(())
}

/// `caster rollback`.
pub(crate) fn run(ctx: &Ctx, input: RollbackInput) -> Result<RollbackOutput, CasterError> {
    let mut out = RollbackOutput::default();
    let roots = roots(ctx);
    if input.list {
        let mut all: Vec<TxnSummary> = roots.iter().flat_map(|(j, _)| Txn::list(j)).collect();
        all.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        out.transactions = all;
        return Ok(out);
    }
    let id = input.txn.as_deref().map(str::trim).unwrap_or("");
    if id.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "rollback needs a transaction ID, or --list",
        ));
    }
    let found = plain_id(id)
        .then(|| roots.iter().find(|(j, _)| j.join(id).join("txn.json").is_file()))
        .flatten();
    let Some((journal, ops)) = found else {
        return Err(
            CasterError::new(ErrorCode::NotFound, format!("no journaled transaction {id}"))
                .with_run("caster rollback --list"),
        );
    };
    out.transactions = Txn::list(journal).into_iter().filter(|t| t.id == id).collect();
    if ctx.opts.plan {
        return Ok(out);
    }
    let go = ctx.opts.yes || (ui::interactive(ctx) && ui::yes(&format!("Restore every file of transaction {id}?")));
    if !go {
        return Ok(out);
    }
    let label = out.transactions.first().map(|t| t.label.clone()).unwrap_or_default();
    let result = {
        // A project's journal and records live in its ops dir (architecture §5).
        let _lock = ops.as_deref().map(opsfs::lock).transpose()?;
        let result = Txn::rollback_with_env(journal, id, &git_env(&ctx.env))?;
        fix_records(ctx, journal, id)?;
        result
    };
    if let Some(ops) = ops {
        ledger_txn(ctx, ops, "rollback", &label, id, TxnOutcome::RolledBack);
    }
    out.transactions = Txn::list(journal).into_iter().filter(|t| t.id == id).collect();
    out.result = Some(result);
    Ok(out)
}
