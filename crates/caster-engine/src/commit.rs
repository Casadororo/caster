//! The engine's own commits (docs/design/specialists.md §3.4, §7.5) and their first writer, a specialist's debt
//! over existing work (§6.2).
//!
//! - **The commit path.** An engine commit goes through `caster_merge::merge::engine_commit`, the commit path of
//!   `merge finish`: in the integration worktree, under the merge lock, never while a merge is staged or the worktree
//!   holds a change, the gate run on its staged tree with `verify` from the integration head, then the commit through
//!   the main root's hooks (`Caster-Stage: engine`), recorded `engine.committed {sha, commit_kind, act}`. Only the
//!   kinds `engine.committed` names, each to its own paths. No op reaches it: only the engine's process commits so.
//! - **Batched per tick.** A step that ends with something to commit hands it to the tick's batch ([`Pending`]); the
//!   tick commits the batch once, after the steps that ended are read and before anything new starts, while no hold of
//!   the owner's is active. A commit that is refused fails its step with the reason.
//! - **Debt.** When the integration head holds a usable exam of a specialist with `[regression] items` and no
//!   `specialists/<id>/proof/debt.toml` ever was in its history ([`debts_due`]), the engine runs those items on the
//!   integration head itself in one proof job (`crate::proof::start_debt`; its step's slice part is `debt@<id>`), and
//!   commits what failed there as `debt.toml` (`crate::proof::measured_debt`), even when nothing failed: the file in
//!   the history is the record that the measurement was made, so it is made once. Afterwards a slice's regression run
//!   fails only on new debt (`crate::proof`), a class-required run stays absolute, and the merge's ratchet lets a
//!   slice only shrink the file. When the debt holds entries, the owner gets one question naming them and the
//!   `caster request` that asks for the backfill.

use caster_contracts::engine::StepRecord;
use caster_contracts::ledger::EngineCommitKind;
use caster_contracts::proof::Debt;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, ProjectHandle, Registry};
use caster_state::proof::ProofView;
use serde_json::json;

pub use caster_merge::merge::EngineCommit;

/// One commit a step hands to the tick's batch: the step it ends, the commit, and the debt it writes (for the card).
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    pub rec: StepRecord,
    pub commit: EngineCommit,
    pub specialist: String,
    pub debt: Debt,
    /// The step's result lines, as measured.
    pub lines: Vec<String>,
}

/// Makes the engine commit `c` ([`caster_merge::merge::engine_commit`], module docs) and returns its SHA.
pub fn land(ctx: &Ctx, c: &EngineCommit) -> Result<String, CasterError> {
    caster_merge::merge::engine_commit(ctx, c)
}

/// Resolves a merge lock an earlier engine's commit left ([`caster_merge::merge::engine_commit_recover`]): its record
/// written when the commit landed, else its files put back; the lock released.
pub fn recover(ctx: &Ctx) -> Result<bool, CasterError> {
    caster_merge::merge::engine_commit_recover(ctx)
}

/// The engine commit of `specialist`'s measured `debt`: `specialists/<id>/proof/debt.toml`, no act.
pub fn debt_commit(specialist: &str, debt: &Debt) -> Result<EngineCommit, CasterError> {
    let text = caster_formats::exam::render_debt(debt).map_err(|e| e.into_error(ErrorCode::Internal))?;
    let n = debt.debt.len();
    let mut c = EngineCommit::default();
    c.kind = EngineCommitKind::Debt;
    c.subject = format!(
        "engine: debt of {specialist}'s first exam over existing work ({n} regression run{} fail{})",
        if n == 1 { "" } else { "s" },
        if n == 1 { "s" } else { "" }
    );
    c.files = vec![(caster_formats::exam::debt_path(specialist), text.into_bytes())];
    Ok(c)
}

/// The specialists whose debt is due (module docs): the integration head holds a usable exam of theirs whose
/// `[regression] items` give a run, and its history never held their `debt.toml` (every branch merged into it
/// searched, `--full-history`). A history that cannot be read makes none due.
pub(crate) fn debts_due(ctx: &Ctx, p: &ProjectHandle, view: &ProofView) -> Vec<String> {
    if !crate::proof::full_sha(&view.integration) {
        return Vec::new();
    }
    view.exams
        .iter()
        .filter(|(id, _)| !view.invalid.contains_key(*id) && p.config.specialists.contains_key(*id))
        .filter(|(id, exam)| !caster_state::proof::regression_runs(exam, id).runs.is_empty())
        .filter(|(id, _)| {
            let path = caster_formats::exam::debt_path(id);
            // Held at the head: the cheap answer, every tick once the debt is recorded.
            let at_head = format!("{}:{path}", view.integration);
            if crate::mech::git(ctx, &p.main_root, &["cat-file", "-e", &at_head]).is_ok_and(|o| o.success()) {
                return false;
            }
            crate::mech::git_ok(
                ctx,
                &p.main_root,
                &["rev-list", "-1", "--full-history", &view.integration, "--", &path],
            )
            .is_ok_and(|out| out.trim().is_empty())
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Whether `specialist`'s measured `debt` may still be committed: the integration worktree's HEAD still holds the
/// head it measured, and `debt.toml` was never in its history (another commit may have brought one since). `Err`
/// says why not.
pub(crate) fn still_due(ctx: &Ctx, specialist: &str, debt: &Debt) -> Result<(), String> {
    let p = ctx.project().map_err(|e| e.message)?;
    let dir = caster_state::paths::integration_dir(p);
    let head = crate::mech::git_ok(ctx, &dir, &["rev-parse", "--verify", "HEAD"]).map_err(|e| e.message)?;
    let holds =
        crate::mech::git(ctx, &dir, &["merge-base", "--is-ancestor", &debt.measured, &head]).is_ok_and(|o| o.success());
    if !holds {
        return Err(format!(
            "the integration head {} no longer holds the measured head {}",
            head.get(..7).unwrap_or_default(),
            debt.measured.get(..7).unwrap_or_default()
        ));
    }
    let path = caster_formats::exam::debt_path(specialist);
    match crate::mech::git_ok(ctx, &dir, &["rev-list", "-1", "--full-history", &head, "--", &path]) {
        Ok(out) if out.trim().is_empty() => Ok(()),
        Ok(out) => Err(format!(
            "{path} is already in the integration branch's history (commit {})",
            out.trim().get(..7).unwrap_or_default()
        )),
        Err(e) => Err(e.message),
    }
}

/// Why an engine commit could not start now, before a job measures what it would commit: a merge is staged (or
/// another engine commit holds the lock), or the integration worktree holds a change. `None` when it can.
pub(crate) fn blocked(ctx: &Ctx, p: &ProjectHandle) -> Option<String> {
    match caster_merge::merge::read_lock(&p.ops_dir) {
        Ok(Some(l)) if l.engine.is_some() => return Some("an engine commit holds the merge lock".into()),
        Ok(Some(l)) => return Some(format!("the merge of {} is staged", l.id)),
        Ok(None) => {}
        Err(e) => return Some(e.message),
    }
    let dir = caster_state::paths::integration_dir(p);
    match crate::mech::git_ok(ctx, &dir, &["status", "--porcelain=v1", "--untracked-files=normal"]) {
        Ok(out) if out.trim().is_empty() => None,
        Ok(_) => Some(format!("the integration worktree {} holds changes", dir.display())),
        Err(e) => Some(e.message),
    }
}

/// The owner's card for a committed debt (module docs): one question naming the runs in debt and the request that
/// asks for the backfill. Best effort: a question that cannot be written is not asked again.
pub(crate) fn ask_backfill(reg: &Registry, ctx: &Ctx, specialist: &str, sha: &str, debt: &Debt) -> Option<u32> {
    if debt.debt.is_empty() {
        return None;
    }
    let sha7 = sha.get(..7).unwrap_or(sha);
    let path = caster_formats::exam::debt_path(specialist);
    let runs: Vec<String> = debt
        .debt
        .iter()
        .take(8)
        .map(|e| {
            let paths = if e.failing.is_empty() {
                String::new()
            } else {
                format!(
                    " ({} failing path{})",
                    e.failing.len(),
                    if e.failing.len() == 1 { "" } else { "s" }
                )
            };
            format!("{}{paths}", caster_state::proof::run_text(&e.item, &e.args))
        })
        .collect();
    let more = debt.debt.len().saturating_sub(runs.len());
    let text = format!("Backfill the debt {path} records: make each listed run pass, then remove its entry");
    let input = json!({
        "title": format!("{specialist}: debt over existing work at {sha7}"),
        "question": format!(
            "The first exam of specialist `{specialist}` found {} regression run{} failing on the work already there; \
             commit {sha7} records them in {path}. Slices now fail only on new debt. To ask for the backfill, run: \
             caster request {specialist} \"{text}\". Answer anything to close this card.",
            debt.debt.len(),
            if debt.debt.len() == 1 { "" } else { "s" },
        ),
        "context": format!(
            "In debt: {}{}.",
            runs.join("; "),
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ),
    });
    let out = reg.run_json(ctx, "ask.add", input).ok()?;
    out.json.get("n")?.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// A refusal an engine commit's step fails with, in one line.
pub(crate) fn refusal(e: &CasterError) -> String {
    format!("{}: {}", e.code.as_str(), e.message)
}
