//! The merge ops (architecture §8.3): `merge plan`, `merge stage`, `merge finish` and `merge abort`.
//!
//! One slice at a time is staged in the integration worktree. The staged merge is kept in
//! `<ops>/merge.lock.json` ([`MergeLock`]), which is the merge lock: while it names one slice, no other slice can
//! be staged. Staging is resumable: after a conflict is resolved (or `merge.regen` fixed), `merge stage <ID>` again
//! picks the remaining commits and finishes the stage; on a complete stage it only reports it again.
//!
//! Enforcement reads the config committed at the integration branch's head, never a lane's copy (§4.3): the
//! charter scope, the protected paths and `merge.regen` at stage, and `gate.verify` at finish, from the head before
//! the merge, so a staged change to `caster.toml` cannot weaken the gate that judges it (R-GATE-01, R-CFG-01).
//! Finish checks the charter scope and the protected paths again on everything the commit would carry, because a
//! conflict resolution or `merge.regen` comes after the stage's check, and refuses when the integration branch moved
//! after the stage.
//!
//! The charter scope comes first (docs/design/specialists.md §7.5, R-SPEC-01): a change to a specialist's canon or
//! exam, or to an instrument, is refused with `CHARTER_SCOPE` unless the slice is that specialist's charter `S` slice
//! an owner act opened, and then only for what its charter step may change ([`crate::lane::charter_refused`]). The
//! owner's Allow never lifts it; it lifts only `PROTECTED_PATH_TOUCHED`, which a charter slice still needs. Right
//! after it, a file another specialist's `produces` lists, changed from a slice off that specialist's tracks, is
//! refused with `FOREIGN_HANDOFF` (docs/design/specialists.md §5.2), which no Allow lifts either.
//!
//! Between the two, a changed exam must parse and lint clean against the integration head's config, or the slice
//! is refused with `EXAM_INVALID` (R-PROOF-02, [`crate::proof`]), which no Allow lifts either: the owner is never
//! asked to allow an exam that cannot merge. Stage reads the exam at the lane head, finish in what the commit
//! carries. Then an exam at the integration head that cannot be used (an owner's commit left it there) refuses, with
//! `EXAM_INVALID` too, every slice whose work it guards, and nothing else ([`crate::proof::guarding_exams`]).
//!
//! For those paths (a specialist's directory and the instrument paths, [`CharterScope`]) the Allow is bound to the
//! commit refused (specialists §9.3): each refusal records the lane head it judged, and only an act naming the
//! commit of the slice's latest protected refusal, while the lane is still at it, lifts them
//! ([`allowed_protected`]). Every other protected path keeps 0.2's Allow.
//!
//! Then a changed exam must not weaken the integration head's (`RATCHET`, R-PROOF-01, [`crate::ratchet`]): only
//! the loosenings of the Allow that lifted this commit's protected refusal lift a weakening, each naming the item,
//! the field and the value. Stage and plan compare the exam at the lane head, finish the one the commit carries.
//!
//! Last, the proof (R-SPEC-03, `crate::proof::judge`): the runs the integration head selects for the slice's diff
//! need a passing receipt the engine recorded for the lane head, measured on the integration head or on an older one
//! whose change since touches nothing they depend on (`PROOF_MISSING`, `PROOF_STALE`), and the items its plan entry
//! rebaselines the owner's accept of that lane head and receipt (`REBASELINE_PENDING`, specialists §6.5, recorded at
//! the lane head, the commit `caster baseline accept` binds to). Stage, plan and finish judge the same pair; no Allow
//! lifts any of them. With the accept, the stage writes the accepted candidate goldens into the merge, after the picks
//! and before `merge.regen` ([`write_goldens`], SP19.d), and finish counts the paths holding their bytes as the
//! accept's, not the lane's, in every check above.
//!
//! The engine's own commits (docs/design/specialists.md §3.4, §7.5: a first exam's `debt.toml` for now) share this
//! commit path and this lock ([`engine_commit`]): the lock names the engine's commit instead of a slice
//! ([`MergeLock::engine`]) while it runs, so no stage starts meanwhile and none may be staged when it starts; the gate
//! runs on its staged tree as on a merge, and the commit goes through the same hooks, recorded `engine.committed`.

use crate::lane::{Lanes, charter_refused, protected_touched};
use crate::proof::{
    BadExam, Carried, EnvRecord, Golden, Proven, accepted_paths, candidate_goldens, guarding_exams, invalid_exams,
    judge, proof_refusal,
};
use crate::ratchet::{self, Ratchet};
use crate::repo::{Repo, child_env, usage, verify_command};
use crate::review::{decision_counts, fix_list, load_for, score};
use caster_contracts::config::ProjectConfig;
use caster_contracts::flow::{GateMode, GateResult, MergeAbort, MergePlan, MergePlanRow, MergeResult, MergeStage};
use caster_contracts::ids::SliceId;
use caster_contracts::input::{MergeAbortInput, MergeFinishInput, MergePlanInput, MergeStageInput};
use caster_contracts::ledger::{
    EngineCommitKind, EngineCommitted, Event, LedgerLine, MergeRefused, MergedEvent, Source,
};
use caster_contracts::owner::StatusEntry;
use caster_contracts::review::Review;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{CharterScope, foreign_handoffs, protected_paths};
use caster_core::conventions::{CommitKind, PRIMARY_EXECUTOR, TRAILER_STAGE};
use caster_core::owner::{allowed_protected, charter_opened};
use caster_formats::{brief, review, secrets, status};
use caster_io::fsx::atomic_write;
use caster_io::gitx::MergeTreeOutcome;
use caster_io::opsfs::{self, OpsLock};
use caster_io::proc::{self, RunOpts};
use caster_io::text::one_line;
use caster_op::Ctx;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The merge lock's file name in the ops dir.
pub const LOCK_FILE: &str = "merge.lock.json";

/// The staged merge of one slice (`<ops>/merge.lock.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeLock {
    pub id: String,
    /// The integration worktree.
    pub dir: String,
    /// The integration branch's head when the merge was staged.
    pub base: String,
    /// The head of the work merged: the reviewed commit, or the engine's fix of its review (E3).
    pub source: String,
    /// The lane branch it came from.
    pub reference: String,
    /// The work holds a merge of the integration branch (an engine fix step's, E3): it is staged whole, with
    /// `merge --squash` of `source`, rather than picked commit by commit.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub squash: bool,
    /// The commits applied, in order.
    pub picked: Vec<String>,
    /// The commits still to apply, after a conflict.
    pub remaining: Vec<String>,
    /// The commit whose pick conflicted, until the conflict is resolved.
    pub conflict: Option<String>,
    /// Whether `merge.regen`'s second run left no change; `None` until it ran.
    pub regen_clean: Option<bool>,
    /// Every commit applied and `merge.regen` clean: ready to finish.
    pub complete: bool,
    pub staged_at: DateTime<Utc>,
    /// The engine's own commit holds the lock ([`engine_commit`]): no slice is staged, `id` is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineLock>,
}

/// What an engine commit that holds the merge lock writes ([`MergeLock::engine`]): enough for the next engine to
/// finish its record or put its files back after a crash ([`engine_commit_recover`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineLock {
    pub kind: EngineCommitKind,
    /// The `ts` of the owner act it carries out; empty for debt.
    pub act: String,
    /// The repository paths it writes.
    pub paths: Vec<String>,
}

/// Who holds the merge lock, in words: the merge of a slice, or the engine's own commit.
fn held_by(l: &MergeLock) -> String {
    match &l.engine {
        Some(e) => format!("the engine's commit of {}", kind_word(e.kind)),
        None => format!("the merge of {}", l.id),
    }
}

/// `<ops>/merge.lock.json`.
pub fn lock_path(ops_dir: &Path) -> PathBuf {
    ops_dir.join(LOCK_FILE)
}

/// The staged merge, if any. A file that does not parse is an `IO` error rather than "nothing staged", so a
/// damaged lock never lets a second slice in.
pub fn read_lock(ops_dir: &Path) -> Result<Option<MergeLock>, CasterError> {
    let path = lock_path(ops_dir);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| {
            CasterError::new(
                ErrorCode::Io,
                format!(
                    "{} does not parse; check the integration worktree, then remove the file",
                    path.display()
                ),
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot read {}: {}", path.display(), e.kind()),
        )),
    }
}

/// The paths a conflicted stage left unmerged in the integration worktree (E3): the engine reads them before it
/// aborts its own stage, so the fix step that serves the merge may change them.
pub fn conflicted_paths(ctx: &Ctx) -> Result<Vec<String>, CasterError> {
    Repo::open(ctx)?.unmerged_paths()
}

fn write_lock(_held: &OpsLock, ops_dir: &Path, lock: &MergeLock) -> Result<(), CasterError> {
    opsfs::write_json(&lock_path(ops_dir), lock)
}

fn remove_lock(_held: &OpsLock, ops_dir: &Path) -> Result<(), CasterError> {
    match std::fs::remove_file(lock_path(ops_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot remove {}: {}", lock_path(ops_dir).display(), e.kind()),
        )),
    }
}

/// Saves the lock under the ops-dir lock.
fn save(repo: &Repo, lock: &MergeLock) -> Result<(), CasterError> {
    let held = opsfs::lock(repo.ops_dir())?;
    write_lock(&held, repo.ops_dir(), lock)
}

fn sha7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn staged_elsewhere(other: &MergeLock) -> CasterError {
    if other.engine.is_some() {
        return CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "{} holds the merge lock in {}; try again once it ends (the engine's next start finishes or undoes \
                 one an engine left)",
                held_by(other),
                other.dir
            ),
        );
    }
    CasterError::new(
        ErrorCode::DirtyTree,
        format!(
            "the merge of {} is staged in {}; finish or abort it first",
            other.id, other.dir
        ),
    )
    .with_run(&format!("caster merge finish {}", other.id))
}

/// The work of a slice and its review hints: the engine's fix of the review (E3), the lane report's SHA, then the
/// review's.
fn hints(repo: &Repo, id: &SliceId, r: Option<&Review>) -> Result<Vec<String>, CasterError> {
    let mut out = Vec::new();
    if let Some(f) = r.and_then(|r| r.fixed.as_ref()) {
        out.push(f.sha.clone());
    }
    if let Some(rep) = repo.last_report(id)? {
        out.push(rep.sha);
    }
    if let Some(r) = r {
        out.push(r.sha.clone());
    }
    Ok(out)
}

/// The paths a lane's work changes against the integration head `base`: from their merge base to `head`.
fn changed(repo: &Repo, base: &str, head: &str) -> Result<Vec<String>, CasterError> {
    repo.git.slice_paths(base, head)
}

/// The paths of `paths` that `CHARTER_SCOPE` refuses for slice `id` under `cfg`, the integration head's config
/// ([`charter_refused`]); the ledger is read only when the slice may change some of them.
fn charter_scope(repo: &Repo, cfg: &ProjectConfig, id: &str, paths: &[String]) -> Result<Vec<String>, CasterError> {
    charter_refused(cfg, id, paths, |specialist| {
        Ok(charter_opened(&repo.charter_events()?, id, specialist))
    })
}

/// Whether a merge refusal of code `code` and message `message` names what the refused slice's own lane can fix with
/// a new commit (docs/design/engine.md §3.2, the fix step), so the engine sends the slice back to its lane with the
/// refusal as a FIX item: `CHARTER_SCOPE` and `FOREIGN_HANDOFF` (drop those changes from the slice), `EXAM_INVALID`
/// for an exam the slice changes (fix it in the slice; not one at the integration head, which no commit of the slice
/// fixes), and `RATCHET` (drop or fix the weakening, or make the kill table pass), unless only the owner's loosening
/// lifts every weakening it names, which is the owner's call. The refusal stands either way: no code is lifted here.
pub fn lane_can_fix(code: ErrorCode, message: &str) -> bool {
    match code {
        ErrorCode::CharterScope | ErrorCode::ForeignHandoff => true,
        ErrorCode::ExamInvalid => message
            .trim_start()
            .split_once(' ')
            .is_some_and(|(_, rest)| rest.starts_with(crate::proof::OWN_EXAM)),
        ErrorCode::Ratchet => !message.contains(ratchet::OWNER_LOOSENS),
        _ => false,
    }
}

/// The `CHARTER_SCOPE` refusal of `paths` for slice `id`. No Allow lifts it, so it names no `allow-protected`
/// command: the change belongs in the specialist's charter slice, which only the owner opens.
fn charter_refusal(id: &str, paths: &[String]) -> CasterError {
    CasterError::new(
        ErrorCode::CharterScope,
        format!(
            "{id} changes a specialist's canon or exam, or an instrument, outside what a charter slice the owner \
             opened may change: {}; no allow-protected act lifts this (R-SPEC-01). Drop these changes from {id}; \
             only the owner opens a charter slice (caster charter open <specialist> \"<goal>\")",
            one_line(&paths.join(", "), 300)
        ),
    )
}

fn sha8(sha: &str) -> String {
    sha.chars().take(8).collect()
}

/// The protected paths of `paths` under `cfg`, the integration head's config: those its protected globs match, then
/// those `scope` holds that only its Windows reading finds (`canon.`, `SPECIA~1`), so no spelling takes a
/// specialist's directory or an instrument path out of the owner's commit-bound Allow. For a path outside the scope
/// this is 0.2's list.
fn protected_of(cfg: &ProjectConfig, scope: &CharterScope, paths: &[String]) -> Result<Vec<String>, CasterError> {
    let mut out = protected_touched(&protected_paths(cfg), paths)?;
    for p in paths {
        let norm = p.replace('\\', "/");
        if scope.holds(&norm) && !out.contains(&norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

/// The `PROTECTED_PATH_TOUCHED` refusal of `paths` for slice `id`. When `bound` names the refused commit (some path
/// is a specialist's directory or an instrument path, whose Allow binds to it), the message and the
/// `allow-protected` command carry its sha8; otherwise both are 0.2's.
fn protected_refusal(id: &str, paths: &[String], bound: Option<&str>) -> CasterError {
    let mut cmd = format!("caster allow-protected {id}");
    if let Some(sha) = bound {
        cmd.push_str(&format!(" --sha {}", sha8(sha)));
    }
    for p in paths {
        cmd.push_str(&format!(" --path {p}"));
    }
    let message = match bound {
        None => format!(
            "{id} changes protected paths: {}; only the owner can allow it",
            one_line(&paths.join(", "), 300)
        ),
        Some(sha) => format!(
            "{id} changes protected paths at {}: {}; only the owner can allow it, for that commit (R-SPEC-01)",
            sha8(sha),
            one_line(&paths.join(", "), 300)
        ),
    };
    CasterError::new(ErrorCode::ProtectedPathTouched, message).with_run(&cmd)
}

/// The `PROTECTED_PATH_TOUCHED` refusal of `protected` at commit `sha`, unless the owner's acts cover them
/// ([`allowed_protected`]: a specialist's directory and the instrument paths only by an Allow bound to the slice's
/// latest refusal at `sha`).
fn unallowed(
    repo: &Repo,
    scope: &CharterScope,
    id: &str,
    protected: &[String],
    sha: &str,
) -> Result<Option<CasterError>, CasterError> {
    if protected.is_empty() || allowed_protected(&repo.allow_events()?, id, protected, scope, sha) {
        return Ok(None);
    }
    let bound = protected.iter().any(|p| scope.holds(p)).then_some(sha);
    Ok(Some(protected_refusal(id, protected, bound)))
}

/// Appends `merge.refused {id, code, paths, sha}` for a refusal of the commit `sha` (written by op `op`) under the
/// ops-dir lock and returns the refusal, so the owner sees the request (`owner state`'s `protected`, the card's
/// `protected_waiting`, app.md §3.10) and can bind an Allow to that commit. When the line cannot be written, the
/// refusal still returns, its message saying the request was not recorded.
fn record_refusal(
    repo: &Repo,
    op: &str,
    id: &str,
    paths: &[String],
    sha: &str,
    mut refusal: CasterError,
) -> CasterError {
    let mut event = MergeRefused::default();
    event.id = id.to_string();
    // Debug prints the serialised name, `PROTECTED_PATH_TOUCHED`.
    event.code = format!("{:?}", refusal.code);
    event.paths = paths.to_vec();
    event.sha = sha.trim().to_ascii_lowercase();
    let written = opsfs::lock(repo.ops_dir()).and_then(|held| repo.record_held(&held, op, Event::MergeRefused(event)));
    if let Err(e) = written {
        refusal.message = format!(
            "{} (the request was not recorded in the ledger: {})",
            refusal.message, e.message
        );
    }
    refusal
}

/// The integration HEAD, when it is still the base the merge was staged on. A commit on the integration branch
/// after the stage leaves the staged work on the old base: the review, the protected-path check and the trusted
/// config of the stage would no longer describe the commit, so the stage is aborted and redone.
fn require_base(repo: &Repo, lock: &MergeLock) -> Result<String, CasterError> {
    let head = repo.git.head()?;
    if head.eq_ignore_ascii_case(lock.base.trim()) {
        return Ok(head);
    }
    Err(CasterError::new(
        ErrorCode::DirtyTree,
        format!(
            "{} moved from {} to {} after {} was staged; abort the merge and stage it again",
            repo.branch(),
            sha7(&lock.base),
            sha7(&head),
            lock.id
        ),
    )
    .with_run(&format!("caster merge abort {}", lock.id)))
}

/// The paths of the exams of `bad`, as a `merge.refused` line names them.
fn exam_paths(bad: &[BadExam]) -> Vec<String> {
    bad.iter().map(|b| b.path.clone()).collect()
}

/// Refuses what a merge commit would carry that the stage's checks refuse: a path outside the slice's charter scope
/// (`CHARTER_SCOPE`), then another specialist's hand-off file (`FOREIGN_HANDOFF`), then an exam that cannot be used
/// (`EXAM_INVALID`, read from the worktree, and an exam at `head` that cannot be used guarding what the commit
/// carries), then a protected path the owner has not allowed for this slice at `source`, the staged lane head; the
/// lane's commits, a conflict resolution and the output of `merge.regen` alike, since the last two come after the
/// stage's check. `rewritten` are the paths `merge finish` writes whole from HEAD's content (the STATUS file and the
/// rendered review), whatever the worktree held.
///
/// Then a changed exam that weakens the integration head's (`RATCHET`, read from the worktree against `head`, the
/// integration HEAD the merge was staged on), unless the loosenings of the Allow bound to `source` lift it; then the
/// proof of the pair (`source`, `head`) again (`PROOF_MISSING`, `PROOF_STALE`), as the stage judged it.
///
/// A `FOREIGN_HANDOFF`, `EXAM_INVALID`, `RATCHET`, `PROOF_MISSING` or `PROOF_STALE` refusal, and a protected
/// refusal naming a specialist's directory or an instrument path, are recorded at `source` (unless `record` is false,
/// under `--plan`): the latter so the owner can bind an Allow to it even when the stage had nothing to refuse. The
/// other protected refusals stay unrecorded, as in 0.2.
///
/// The goldens the owner's accept takes (SP19.d), which the stage wrote, are the accept's, not the lane's: a path
/// under one of their directories whose bytes are the candidate's, or that the candidate lacks and the worktree no
/// longer holds ([`accepted_paths`], [`candidate_goldens`]), is out of every check above; the proof judged last still
/// wants the accept bound to `source`, so without it nothing merges. Any other bytes there stay the lane's.
fn refuse_pending_protected(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    head: &str,
    source: &str,
    rewritten: &[&str],
    record: bool,
) -> Result<(), CasterError> {
    let rewritten: Vec<String> = rewritten
        .iter()
        .map(|p| p.trim().trim_start_matches("./").replace('\\', "/"))
        .collect();
    let named = repo.pending_paths()?;
    let (goldens, records) = candidate_goldens(repo, cfg, id, head, source)?;
    let accepted = accepted_paths(repo, &goldens, &records, &named)?;
    let named: Vec<String> = named.into_iter().filter(|p| !accepted.contains(p)).collect();
    let pending: Vec<String> = named
        .iter()
        .map(|p| p.replace('\\', "/"))
        .filter(|p| !rewritten.contains(p))
        .collect();
    let charter = charter_scope(repo, cfg, id, &pending)?;
    if !charter.is_empty() {
        return Err(charter_refusal(id, &charter));
    }
    refuse_handoff(repo, cfg, "merge.finish", id, source, &pending, record)?;
    // The exams by the names git gives them (a `\` in a name is no separator where git runs); the rewritten paths
    // are never an exam.
    let bad = invalid_exams(repo, cfg, &named, Carried::Worktree)?;
    if !bad.is_empty() {
        let refusal = crate::proof::refusal(id, &bad);
        if !record {
            return Err(refusal);
        }
        return Err(record_refusal(
            repo,
            "merge.finish",
            id,
            &exam_paths(&bad),
            source,
            refusal,
        ));
    }
    // By the names git gives them, as the stage reads the diff; the rewritten paths are finish's own.
    let carried: Vec<String> = named
        .iter()
        .filter(|p| !rewritten.contains(&p.replace('\\', "/")))
        .cloned()
        .collect();
    refuse_guarded(repo, cfg, "merge.finish", id, head, source, &carried, record)?;
    let scope = CharterScope::of(cfg)?;
    let protected = protected_of(cfg, &scope, &pending)?;
    let Some(refusal) = unallowed(repo, &scope, id, &protected, source)? else {
        let r = ratchet::weakenings(repo, cfg, id, &named, Carried::Worktree, head, source)?;
        refuse_ratchet(repo, "merge.finish", id, source, &r, record)?;
        return refuse_proof(repo, cfg, "merge.finish", id, head, source, record);
    };
    let bound = protected.iter().any(|p| scope.holds(p));
    if !record {
        return Err(unrecorded(refusal, bound));
    }
    if bound {
        return Err(record_refusal(repo, "merge.finish", id, &protected, source, refusal));
    }
    Err(refusal)
}

/// The `FOREIGN_HANDOFF` refusal of slice `id` at its lane head `lane`, whose work is `paths`, under `cfg`, the
/// config at the integration head ([`foreign_handoffs`]), recorded as `merge.refused` (the hand-off files, the lane
/// head) by op `op` unless `record` is false (under `--plan`); none when it changes no other specialist's hand-off.
fn refuse_handoff(
    repo: &Repo,
    cfg: &ProjectConfig,
    op: &str,
    id: &str,
    lane: &str,
    paths: &[String],
    record: bool,
) -> Result<(), CasterError> {
    let found = foreign_handoffs(cfg, id, paths)?;
    if found.is_empty() {
        return Ok(());
    }
    let refusal = crate::proof::handoff_refusal(id, &found);
    if !record {
        return Err(refusal);
    }
    let paths = crate::proof::handoff_paths(&found);
    Err(record_refusal(repo, op, id, &paths, lane, refusal))
}

/// The `EXAM_INVALID` refusal of slice `id` at its lane head `lane`, whose work is `paths`, for the exams at the
/// integration head `head` that cannot be used under `cfg` and guard that work ([`guarding_exams`]), recorded as
/// `merge.refused` (their paths, the lane head) by op `op` unless `record` is false (under `--plan`); none when no
/// such exam guards it.
#[allow(clippy::too_many_arguments)]
fn refuse_guarded(
    repo: &Repo,
    cfg: &ProjectConfig,
    op: &str,
    id: &str,
    head: &str,
    lane: &str,
    paths: &[String],
    record: bool,
) -> Result<(), CasterError> {
    let held = guarding_exams(repo, cfg, id, head, paths)?;
    if held.is_empty() {
        return Ok(());
    }
    let refusal = crate::proof::guarding_refusal(id, &held);
    if !record {
        return Err(refusal);
    }
    let exams: Vec<String> = held.iter().map(|g| g.path.clone()).collect();
    Err(record_refusal(repo, op, id, &exams, lane, refusal))
}

/// The `RATCHET` refusal of what `r` found for slice `id` at the judged commit `sha`, recorded as `merge.refused` by
/// op `op` unless `record` is false (under `--plan`); none when nothing weakens.
fn refuse_ratchet(repo: &Repo, op: &str, id: &str, sha: &str, r: &Ratchet, record: bool) -> Result<(), CasterError> {
    if r.weak.is_empty() {
        return Ok(());
    }
    let refusal = ratchet::refusal(id, sha, r);
    if !record {
        return Err(refusal);
    }
    Err(record_refusal(
        repo,
        op,
        id,
        &ratchet::exam_paths(&r.weak),
        sha,
        refusal,
    ))
}

/// The `PROOF_MISSING`, `PROOF_STALE` or `REBASELINE_PENDING` refusal of slice `id` at its lane head `lane` on the
/// integration head `head` under `cfg`, the config committed there ([`judge`]), recorded as `merge.refused` (the exams
/// whose items it selects, the lane head) by op `op` unless `record` is false (under `--plan`, which says an accept
/// binds only a recorded refusal); none when its proof passed.
fn refuse_proof(
    repo: &Repo,
    cfg: &ProjectConfig,
    op: &str,
    id: &str,
    head: &str,
    lane: &str,
    record: bool,
) -> Result<(), CasterError> {
    let judged = judge(repo, cfg, &repo.receipts()?, &repo.accept_events()?, id, head, lane)?;
    let Some(mut refusal) = proof_refusal(id, head, lane, &judged) else {
        return Ok(());
    };
    if !record {
        if refusal.code == ErrorCode::RebaselinePending {
            refusal.message.push_str(
                " (not recorded under --plan; an accept binds only a refusal the ledger records, so run it without \
                 --plan first)",
            );
        }
        return Err(refusal);
    }
    Err(record_refusal(repo, op, id, &judged.exams, lane, refusal))
}

/// A refusal `--plan` returns without recording it. One bound to the commit says so: `allow-protected --sha` binds
/// only a refusal the ledger records. Any other is 0.2's.
fn unrecorded(mut refusal: CasterError, bound: bool) -> CasterError {
    if bound {
        refusal.message.push_str(
            " (not recorded under --plan; allow-protected --sha binds only a refusal the ledger records, so run it \
             without --plan first)",
        );
    }
    refusal
}

/// The output of a stage, from its lock and review.
fn stage_output(lock: &MergeLock, r: &Review) -> MergeStage {
    let mut out = MergeStage::default();
    out.id = lock.id.clone();
    out.picked = lock.picked.clone();
    out.regen_clean = lock.regen_clean.unwrap_or(false);
    out.fix_list = fix_list(r);
    out.fixed = r
        .fixed
        .as_ref()
        .filter(|f| f.sha.trim().eq_ignore_ascii_case(lock.source.trim()))
        .map(|f| f.sha.clone());
    out
}

/// `merge plan <ID>...`: for each slice in the order given, whether it can merge now and what blocks it. A slice
/// whose work conflicts with an earlier slice's names it.
pub fn plan(ctx: &Ctx, input: MergePlanInput) -> Result<MergePlan, CasterError> {
    let repo = Repo::open(ctx)?;
    let ids: Vec<&str> = input.ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if ids.is_empty() {
        return Err(usage("give one or more slice IDs"));
    }
    let head = repo.integration_head()?;
    let trusted = repo.trusted_at(&head)?;
    let lanes = Lanes::scan(&repo, &head)?;
    let events = repo.allow_events()?;
    let accepts = repo.accept_events()?;
    let receipts = repo.receipts()?;
    let staged = read_lock(repo.ops_dir())?;
    let mut rows: Vec<MergePlanRow> = Vec::new();
    let mut heads: Vec<(String, String)> = Vec::new();
    for raw in ids {
        let mut row = MergePlanRow::default();
        row.id = raw.to_string();
        if rows.iter().any(|r| r.id == raw) {
            continue;
        }
        let Some(id) = repo.grammar().parse(raw) else {
            row.blockers.push("not a slice ID of this project ([ids])".into());
            rows.push(row);
            continue;
        };
        match &staged {
            Some(l) if l.engine.is_none() && l.id == id.raw => {
                row.blockers.push(format!("staged; run caster merge finish {}", id.raw))
            }
            Some(l) if l.engine.is_some() => row.blockers.push(format!("{} holds the merge lock", held_by(l))),
            Some(l) => row.blockers.push(format!("the merge of {} is staged", l.id)),
            None => {}
        }
        let review = crate::review::load(&crate::review::review_path(repo.ops_dir(), &repo.review_key(&id)))?;
        match &review {
            None => row.blockers.push("no review recorded".into()),
            Some(r) => {
                let undecided = review::undecided(r);
                if !undecided.is_empty() {
                    let n: Vec<String> = undecided.iter().map(u32::to_string).collect();
                    row.blockers.push(format!("undecided findings: {}", n.join(", ")));
                }
            }
        }
        if repo.last_commit_touching(&head, &repo.brief_path(&id))?.is_none() {
            row.blockers.push(format!("brief not committed on {}", repo.branch()));
        }
        let hints = hints(&repo, &id, review.as_ref())?;
        match lanes.source(&repo, &id, &hints)? {
            None => row.blockers.push("no lane commits found".into()),
            Some(src) if src.commits.is_empty() => row
                .blockers
                .push(format!("nothing to merge: the work is already on {}", repo.branch())),
            Some(src) => {
                if let Some(r) = &review
                    && !src.head.eq_ignore_ascii_case(r.covered())
                {
                    row.blockers.push(format!(
                        "review stale: the lane moved to {} after the review at {}",
                        sha7(&src.head),
                        sha7(r.covered())
                    ));
                }
                let paths = changed(&repo, &head, &src.head)?;
                let charter = charter_scope(&repo, &trusted, &id.raw, &paths)?;
                if !charter.is_empty() {
                    row.blockers.push(format!(
                        "changes paths only a charter slice the owner opened may change (CHARTER_SCOPE): {}",
                        one_line(&charter.join(", "), 200)
                    ));
                }
                let foreign = foreign_handoffs(&trusted, &id.raw, &paths)?;
                if !foreign.is_empty() {
                    row.blockers.push(format!(
                        "changes a file another specialist produces, off its tracks (FOREIGN_HANDOFF): {}",
                        one_line(&crate::proof::handoff_summary(&foreign), 300)
                    ));
                }
                let bad = invalid_exams(&repo, &trusted, &paths, Carried::Commit(&src.head))?;
                if !bad.is_empty() {
                    row.blockers.push(format!(
                        "changes an exam that cannot be used (EXAM_INVALID): {}",
                        one_line(&crate::proof::summary(&bad), 400)
                    ));
                }
                let held = guarding_exams(&repo, &trusted, &id.raw, &head, &paths)?;
                if !held.is_empty() {
                    row.blockers.push(format!(
                        "an exam at {}'s head that cannot be used guards its work (EXAM_INVALID): {}",
                        repo.branch(),
                        one_line(&crate::proof::guarding_summary(&held), 400)
                    ));
                }
                let scope = CharterScope::of(&trusted)?;
                row.protected = protected_of(&trusted, &scope, &paths)?;
                if !row.protected.is_empty() && !allowed_protected(&events, &id.raw, &row.protected, &scope, &src.head)
                {
                    let at = if row.protected.iter().any(|p| scope.holds(p)) {
                        format!(" for {}", sha8(&src.head))
                    } else {
                        String::new()
                    };
                    row.blockers.push(format!(
                        "changes protected paths without an allow-protected act{at}: {}",
                        one_line(&row.protected.join(", "), 200)
                    ));
                }
                let weak = ratchet::weakenings(
                    &repo,
                    &trusted,
                    &id.raw,
                    &paths,
                    Carried::Commit(&src.head),
                    &head,
                    &src.head,
                )?;
                if !weak.weak.is_empty() {
                    row.blockers.push(format!(
                        "weakens an exam or what it is measured against (RATCHET): {}",
                        one_line(&ratchet::summary(&weak.weak), 400)
                    ));
                }
                match judge(&repo, &trusted, &receipts, &accepts, &id.raw, &head, &src.head)?.proven {
                    Proven::Missing(why) => row.blockers.push(format!(
                        "has no passing proof receipt for {} (PROOF_MISSING): {}",
                        sha8(&src.head),
                        one_line(&crate::proof::reasons(&why), 400)
                    )),
                    Proven::Stale(why) => row.blockers.push(format!(
                        "its proof receipt no longer stands; only a proof job runs again (PROOF_STALE): {}",
                        one_line(&crate::proof::reasons(&why), 400)
                    )),
                    Proven::Pending(items) => row.blockers.push(format!(
                        "the candidate goldens of the items it rebaselines wait for the owner's accept for {} \
                         (REBASELINE_PENDING), which binds the refusal `caster merge stage` records, never this plan: \
                         {}",
                        sha8(&src.head),
                        one_line(&crate::proof::reasons(&items), 400)
                    )),
                    Proven::Table(why) => row.blockers.push(format!(
                        "its candidate goldens have no passing kill table (RATCHET): {}",
                        one_line(&crate::proof::reasons(&why), 400)
                    )),
                    Proven::Passed => {}
                }
                if let MergeTreeOutcome::Conflicts { paths, .. } = repo.git.merge_tree("", &head, &src.head)? {
                    row.blockers.push(format!(
                        "conflicts with {} in {}",
                        repo.branch(),
                        one_line(&paths.join(", "), 200)
                    ));
                }
                for (earlier, other) in &heads {
                    if let MergeTreeOutcome::Conflicts { paths, .. } = repo.git.merge_tree("", other, &src.head)? {
                        row.blockers.push(format!(
                            "conflicts with {earlier} (merged first) in {}",
                            one_line(&paths.join(", "), 200)
                        ));
                    }
                }
                heads.push((id.raw.clone(), src.head.clone()));
                row.commits = src.commits;
            }
        }
        row.ready = row.blockers.is_empty();
        rows.push(row);
    }
    let mut out = MergePlan::default();
    out.rows = rows;
    Ok(out)
}

/// `merge stage <ID>`: refuses on a dirty integration worktree, while another slice is staged, without a review,
/// on a stale review, on paths outside the slice's charter scope, on another specialist's hand-off file changed off
/// its tracks, on a changed exam that cannot be used, on work an exam at the integration head that cannot be used
/// guards, on protected paths the owner has not allowed, on a changed exam that weakens the integration head's,
/// without a passing proof receipt that stands for the lane head (`PROOF_MISSING`, `PROOF_STALE`), and without the
/// owner's accept of the items its plan entry rebaselines (`REBASELINE_PENDING`); then picks the lane's commits with
/// `cherry-pick -n`, runs `merge.regen` twice and returns the FIX list.
///
/// A review the engine's fix step fixed (E3, [`Review::covered`]) covers the lane up to the fix: the reviewed
/// commit is an ancestor of it (checked when the fix was recorded), and the commits after it are the fix step's.
/// A lane whose work holds a merge commit (the fix step merged the integration branch into it) is staged whole
/// with `merge --squash`, which keeps the merge's conflict resolution.
///
/// An engine step's session never stages, finishes or aborts a merge ([`caster_op::refuse_engine_step`], E3): the
/// engine runs its merges itself, and the 0.1 flow's merger subagent keeps all three.
pub fn stage(ctx: &Ctx, input: MergeStageInput) -> Result<MergeStage, CasterError> {
    caster_op::refuse_engine_step(&ctx.env, "merge stage")?;
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    repo.require_on_integration()?;
    repo.refuse_replace_refs("merge stage")?;
    let key = repo.review_key(&id);
    if let Some(lock) = read_lock(repo.ops_dir())? {
        if lock.id != id.raw {
            return Err(staged_elsewhere(&lock));
        }
        let r = load_for(&repo, &key, &id.raw, ErrorCode::ReviewMissing)?;
        let head = require_base(&repo, &lock)?;
        if lock.complete || ctx.plan_only() {
            return Ok(stage_output(&lock, &r));
        }
        let trusted = repo.trusted_at(&head)?;
        return continue_stage(&repo, lock, &trusted, &r);
    }

    let dirty = repo.git.dirty()?;
    if dirty > 0 {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "the integration worktree {} has {dirty} changed path{}; commit or clean them first",
                repo.dir.display(),
                if dirty == 1 { "" } else { "s" }
            ),
        ));
    }
    let head = repo.git.head()?;
    let trusted = repo.trusted_at(&head)?;
    let r = load_for(&repo, &key, &id.raw, ErrorCode::ReviewMissing)?;
    let lanes = Lanes::scan(&repo, &head)?;
    let src = lanes
        .source(&repo, &id, &hints(&repo, &id, Some(&r))?)?
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("no lane commits of {} found beyond {}", id.raw, repo.branch()),
            )
        })?;
    if !src.head.eq_ignore_ascii_case(r.covered()) {
        return Err(CasterError::new(
            ErrorCode::ReviewStale,
            format!(
                "the lane of {} moved to {} after the review at {}; review it again",
                id.raw,
                sha7(&src.head),
                sha7(r.covered())
            ),
        )
        .with_run(&format!("caster review packet {}", id.raw)));
    }
    if src.commits.is_empty() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!(
                "nothing to merge: the work of {} is already on {}",
                id.raw,
                repo.branch()
            ),
        ));
    }
    // The charter scope first: the owner's Allow never lifts it (R-SPEC-01). Each refusal records the lane head it
    // judged, the commit an Allow binds to.
    let paths = changed(&repo, &head, &src.head)?;
    let charter = charter_scope(&repo, &trusted, &id.raw, &paths)?;
    if !charter.is_empty() {
        let refusal = charter_refusal(&id.raw, &charter);
        if ctx.plan_only() {
            return Err(refusal);
        }
        return Err(record_refusal(
            &repo,
            "merge.stage",
            &id.raw,
            &charter,
            &src.head,
            refusal,
        ));
    }
    // A hand-off file another specialist produces, right after (§5.2): no Allow lifts it either.
    refuse_handoff(
        &repo,
        &trusted,
        "merge.stage",
        &id.raw,
        &src.head,
        &paths,
        !ctx.plan_only(),
    )?;
    // A changed exam, at the lane head, against the integration head's config (R-PROOF-02): before the
    // protected-path check, so the owner is never asked for an Allow on an exam that cannot merge.
    let bad = invalid_exams(&repo, &trusted, &paths, Carried::Commit(&src.head))?;
    if !bad.is_empty() {
        let refusal = crate::proof::refusal(&id.raw, &bad);
        if ctx.plan_only() {
            return Err(refusal);
        }
        return Err(record_refusal(
            &repo,
            "merge.stage",
            &id.raw,
            &exam_paths(&bad),
            &src.head,
            refusal,
        ));
    }
    // An exam at the integration head that cannot be used refuses the work it guards (SP14.c), also before the
    // protected-path check: no Allow lifts it either.
    refuse_guarded(
        &repo,
        &trusted,
        "merge.stage",
        &id.raw,
        &head,
        &src.head,
        &paths,
        !ctx.plan_only(),
    )?;
    let scope = CharterScope::of(&trusted)?;
    let protected = protected_of(&trusted, &scope, &paths)?;
    if let Some(refusal) = unallowed(&repo, &scope, &id.raw, &protected, &src.head)? {
        if ctx.plan_only() {
            return Err(unrecorded(refusal, protected.iter().any(|p| scope.holds(p))));
        }
        return Err(record_refusal(
            &repo,
            "merge.stage",
            &id.raw,
            &protected,
            &src.head,
            refusal,
        ));
    }
    // A changed exam never weakens the integration head's (R-PROOF-01): after the protected-path check, since only
    // the loosenings of the Allow that lifted it, bound to this commit, lift a weakening.
    let weak = ratchet::weakenings(
        &repo,
        &trusted,
        &id.raw,
        &paths,
        Carried::Commit(&src.head),
        &head,
        &src.head,
    )?;
    refuse_ratchet(&repo, "merge.stage", &id.raw, &src.head, &weak, !ctx.plan_only())?;
    // The proof last (R-SPEC-03): a passing receipt the engine recorded for the lane head, for the runs the
    // integration head selects; no Allow lifts it.
    refuse_proof(
        &repo,
        &trusted,
        "merge.stage",
        &id.raw,
        &head,
        &src.head,
        !ctx.plan_only(),
    )?;

    let lock = MergeLock {
        id: id.raw.clone(),
        dir: repo.dir.display().to_string(),
        base: head,
        squash: src.merges,
        remaining: if src.merges {
            vec![src.head.clone()]
        } else {
            src.commits
        },
        source: src.head,
        reference: src.reference,
        staged_at: ctx.now(),
        ..MergeLock::default()
    };
    if ctx.plan_only() {
        let mut out = stage_output(&lock, &r);
        out.picked = lock.remaining.clone();
        out.regen_clean = trusted.merge.regen.trim().is_empty();
        return Ok(out);
    }
    {
        // Claim the merge lock; a concurrent stage may have claimed it since the read above.
        let held = opsfs::lock(repo.ops_dir())?;
        if let Some(other) = read_lock(repo.ops_dir())? {
            return Err(staged_elsewhere(&other));
        }
        write_lock(&held, repo.ops_dir(), &lock)?;
    }
    continue_stage(&repo, lock, &trusted, &r)
}

/// Picks the remaining commits one by one, then runs `merge.regen`, saving the lock after each step.
fn continue_stage(
    repo: &Repo,
    mut lock: MergeLock,
    trusted: &ProjectConfig,
    r: &Review,
) -> Result<MergeStage, CasterError> {
    let resume = format!("caster merge stage {}", lock.id);
    if lock.conflict.is_some() {
        let unmerged = repo.unmerged_paths()?;
        if !unmerged.is_empty() {
            return Err(CasterError::new(
                ErrorCode::MergeConflict,
                format!(
                    "the merge of {} still has conflicts in {}",
                    lock.id,
                    one_line(&unmerged.join(", "), 200)
                ),
            )
            .with_run(&resume));
        }
        lock.conflict = None;
        save(repo, &lock)?;
    }
    while let Some(sha) = lock.remaining.first().cloned() {
        let applied = if lock.squash {
            squash_no_commit(repo, &sha)
        } else {
            repo.git.cherry_pick_no_commit(std::slice::from_ref(&sha))
        };
        match applied {
            Ok(()) => {
                lock.remaining.remove(0);
                lock.picked.push(sha);
                save(repo, &lock)?;
            }
            Err(e) if e.code == ErrorCode::MergeConflict => {
                lock.remaining.remove(0);
                lock.picked.push(sha.clone());
                lock.conflict = Some(sha.clone());
                save(repo, &lock)?;
                return Err(CasterError::new(
                    ErrorCode::MergeConflict,
                    format!(
                        "picking {} for {}: {}; resolve the conflicts in {} and `git add` them, then stage again \
                         (or abort)",
                        sha7(&sha),
                        lock.id,
                        e.message,
                        repo.dir.display()
                    ),
                )
                .with_run(&resume));
            }
            Err(e) => {
                // Nothing usable is staged: restore the worktree and release the lock.
                let _ = restore(repo);
                let held = opsfs::lock(repo.ops_dir())?;
                remove_lock(&held, repo.ops_dir())?;
                return Err(e);
            }
        }
    }
    // The goldens the owner's accept takes (SP19.d), after the picks and before `merge.regen`, which sees them; judged
    // again here, so a stage resumed after a conflict writes what the proof says now.
    let (goldens, records) = crate::proof::accepted_goldens(repo, trusted, &lock.id, &lock.base, &lock.source)?;
    if !goldens.is_empty() {
        let cap = u64::from(trusted.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
        write_goldens(repo, &lock.id, &goldens, &records, cap)?;
    }
    let regen = trusted.merge.regen.trim();
    if regen.is_empty() {
        lock.regen_clean = Some(true);
    } else {
        let timeout = Duration::from_secs(u64::from(trusted.gate.timeout_min.max(1)) * 60);
        let ran = run_regen(repo, regen, timeout).and_then(|()| {
            repo.add_all()?;
            run_regen(repo, regen, timeout)?;
            repo.git.worktree_matches_index()
        });
        match ran {
            Ok(clean) => lock.regen_clean = Some(clean),
            Err(e) => {
                lock.regen_clean = Some(false);
                save(repo, &lock)?;
                return Err(e);
            }
        }
        if lock.regen_clean == Some(false) {
            save(repo, &lock)?;
            return Err(CasterError::new(
                ErrorCode::RegenDirty,
                format!(
                    "merge.regen is not repeatable: its second run changed the tree of {}",
                    lock.id
                ),
            )
            .with_run(&format!("caster merge abort {}", lock.id)));
        }
    }
    lock.complete = true;
    save(repo, &lock)?;
    Ok(stage_output(&lock, r))
}

/// Stages the whole work up to `sha` without committing (`git merge --squash`): for a lane that merged the
/// integration branch, so its resolution of a conflict is kept (E3). A conflict is `MERGE_CONFLICT`, as for a pick.
fn squash_no_commit(repo: &Repo, sha: &str) -> Result<(), CasterError> {
    let out = repo.git_raw(&["merge", "--squash", "--quiet", sha])?;
    if out.success() {
        return Ok(());
    }
    let paths = repo.unmerged_paths()?;
    if paths.is_empty() {
        let why = out
            .stderr
            .lines()
            .chain(out.stdout.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("failed");
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git merge --squash {}: {}", sha7(sha), one_line(why, 200)),
        ));
    }
    Err(CasterError::new(
        ErrorCode::MergeConflict,
        format!("merge --squash conflicts in {}", one_line(&paths.join(", "), 200)),
    ))
}

/// The files a golden directory gets, each path and its bytes.
type Written = Vec<(PathBuf, Vec<u8>)>;

/// Writes the goldens the owner's accept takes for slice `id` (SP19.d, specialists §6.5) into the integration
/// worktree, under the merge lock, as `merge.regen`'s output is written: each golden directory made exactly the
/// candidate's files (the old directory removed, so a file the candidate lacks goes), each file read again from its
/// run's evidence directory without following a link and hashed against its manifest now, all of them before anything
/// is written, at most `cap` bytes per golden. Then each environment record of `records` (a specialist's `env.toml`
/// that the integration head lacks, SP19.e) as its text gives it. A link or reparse point on the way in the worktree is
/// refused. The directories and records are staged (`git add --all`), so `merge abort` undoes them.
fn write_goldens(
    repo: &Repo,
    id: &str,
    goldens: &[Golden],
    records: &[EnvRecord],
    cap: u64,
) -> Result<(), CasterError> {
    let refused = |why: String| {
        CasterError::new(
            ErrorCode::ProofMissing,
            format!(
                "the merge of {id} cannot write the goldens the owner accepted: {why}; nothing was written. Abort \
                 the merge; a proof job that runs again (a new lane commit) keeps new candidates"
            ),
        )
        .with_run(&format!("caster merge abort {id}"))
    };
    // Each golden directory, and each file to write there with its bytes.
    let mut read: Vec<(PathBuf, Written)> = Vec::new();
    let mut names: Vec<(String, String)> = Vec::new();
    for g in goldens {
        let dir = g.dir.split('/').fold(repo.dir.clone(), |at, part| at.join(part));
        let mut total = 0u64;
        let mut files = Vec::new();
        for f in &g.files {
            let from =
                crate::proof::walk(&g.bundle, &f.path, true).map_err(|why| refused(format!("{}: {why}", g.item)))?;
            let bytes = std::fs::read(&from).map_err(|e| refused(format!("{}: {}", from.display(), e.kind())))?;
            total += bytes.len() as u64;
            if bytes.len() as u64 != f.bytes || caster_io::fsx::sha256_hex(&bytes) != f.sha256.trim() || total > cap {
                return Err(refused(format!(
                    "{}'s {:?} is not the file its manifest hashed",
                    g.item, f.path
                )));
            }
            let to = f.path.split('/').fold(dir.clone(), |at, part| at.join(part));
            names.push((format!("{}/{}", g.dir, f.path), repo.blob_name(&bytes)?));
            files.push((to, bytes));
        }
        read.push((dir, files));
    }
    for r in records {
        names.push((r.path.clone(), repo.blob_name(r.text.as_bytes())?));
    }
    let denied = |at: &Path| {
        CasterError::new(
            ErrorCode::PolicyDenied,
            format!(
                "the merge of {id} writes no golden through {}: a link or a reparse point",
                at.display()
            ),
        )
    };
    let written = (|| {
        for (dir, files) in &read {
            if let Some(link) = caster_io::fsx::link_below(&repo.dir, dir) {
                return Err(denied(&link));
            }
            match std::fs::symlink_metadata(dir) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(dir),
                Ok(_) => std::fs::remove_file(dir),
                Err(_) => Ok(()),
            }
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot remove {}: {}", dir.display(), e.kind())))?;
            for (to, bytes) in files {
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        CasterError::new(
                            ErrorCode::Io,
                            format!("cannot create {}: {}", parent.display(), e.kind()),
                        )
                    })?;
                }
                if let Some(link) = caster_io::fsx::link_below(&repo.dir, to) {
                    return Err(denied(&link));
                }
                atomic_write(to, bytes)?;
            }
        }
        for r in records {
            let to = r.path.split('/').fold(repo.dir.clone(), |at, part| at.join(part));
            if let Some(link) = caster_io::fsx::link_below(&repo.dir, &to) {
                return Err(denied(&link));
            }
            atomic_write(&to, r.text.as_bytes())?;
        }
        Ok(())
    })();
    // Staged whatever happened, so `merge abort` (a hard reset) takes back a write that stopped half-way too.
    let abort = |e: CasterError| e.with_run(&format!("caster merge abort {id}"));
    let paths = goldens.iter().map(|g| &g.dir).chain(records.iter().map(|r| &r.path));
    for path in paths {
        let added = repo.git_text(&["--literal-pathspecs", "add", "--all", "--", path]);
        if written.is_ok() {
            added.map_err(abort)?;
        }
    }
    written.map_err(abort)?;
    // The merge commit carries what git stages: a filter (`.gitattributes`, `core.autocrlf`, Git LFS) that changes
    // the bytes as git stages them would carry a golden nobody judged.
    for (path, blob) in &names {
        let staged = repo.git_text(&["--literal-pathspecs", "ls-files", "-s", "-z", "--", path])?;
        let same = staged.split('\0').filter_map(|e| e.split_once('\t')).any(|(meta, p)| {
            p == path
                && meta
                    .split_whitespace()
                    .nth(1)
                    .is_some_and(|o| o.eq_ignore_ascii_case(blob))
        });
        if !same {
            return Err(abort(CasterError::new(
                ErrorCode::PolicyDenied,
                format!(
                    "the merge of {id} cannot carry the golden {path} as the owner accepted it: git stages other bytes \
                     (a filter of `.gitattributes`, `core.autocrlf` or Git LFS changes them), so the merge commit would \
                     hold a golden the proof never judged"
                ),
            )));
        }
    }
    Ok(())
}

/// Runs `merge.regen` once through `sh -c` in the integration worktree.
fn run_regen(repo: &Repo, regen: &str, timeout: Duration) -> Result<(), CasterError> {
    let opts = RunOpts {
        cwd: Some(repo.dir.clone()),
        timeout: Some(timeout),
        env: child_env(repo.ctx),
        stdin: None,
    };
    let out = proc::run("sh", &["-c", regen], &opts)?;
    if out.success() {
        return Ok(());
    }
    let why = if out.timed_out {
        "timed out".to_string()
    } else {
        format!("exit {}", out.code.map_or_else(|| "-".to_string(), |c| c.to_string()))
    };
    Err(CasterError::new(
        ErrorCode::GateFailed,
        format!("merge.regen failed ({why})"),
    ))
}

/// Puts the integration worktree back at its HEAD: drops any pick in progress and every staged change.
fn restore(repo: &Repo) -> Result<(), CasterError> {
    let _ = repo.git_raw(&["cherry-pick", "--quit"]);
    repo.git_text(&["reset", "--quiet", "--hard", "HEAD"]).map(|_| ())
}

/// The brief's title at a commit, for the default merge summary.
fn brief_title(repo: &Repo, commit: &str, path: &str) -> Option<String> {
    let text = repo.git.show_file(commit, path).ok().flatten()?;
    let b = brief::parse(&text).ok()?;
    Some(b.title.trim().to_string()).filter(|t| !t.is_empty())
}

/// A file's content at a commit, or empty when it is not there.
fn at_head(repo: &Repo, head: &str, rel: &str) -> Result<String, CasterError> {
    Ok(repo.git.show_file(head, rel)?.unwrap_or_default())
}

fn write_file(dir: &Path, rel: &str, text: &str) -> Result<(), CasterError> {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot create {}: {}", parent.display(), e.kind()),
            )
        })?;
    }
    atomic_write(&path, text.as_bytes())
}

/// `merge finish <ID> [--summary T]`: with the stage complete on an unmoved integration HEAD, the review clean, and
/// in the merged tree no path outside the charter scope, no changed exam that cannot be used, no protected path
/// the owner has not allowed, no weakened exam, and the proof of the staged pair still passing
/// ([`refuse_pending_protected`]), writes the STATUS line and the rendered
/// review, re-runs the acceptance lines and the gate (verify from the integration HEAD before this merge) through
/// `ctx.providers.gate`, commits with the merge subject and trailers through the hooks, and records `merged`.
/// Refused in an engine step's session, as [`stage`] is.
pub fn finish(ctx: &Ctx, input: MergeFinishInput) -> Result<MergeResult, CasterError> {
    caster_op::refuse_engine_step(&ctx.env, "merge finish")?;
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    repo.require_on_integration()?;
    repo.refuse_replace_refs("merge finish")?;
    let lock = match read_lock(repo.ops_dir())? {
        Some(l) if l.engine.is_none() && l.id == id.raw => l,
        Some(l) if l.engine.is_some() => {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("{} is not staged; {} holds the merge lock", id.raw, held_by(&l)),
            ));
        }
        Some(l) => {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("{} is not staged; the staged merge is {}'s", id.raw, l.id),
            ));
        }
        None => {
            return Err(
                CasterError::new(ErrorCode::NotFound, format!("{} is not staged", id.raw))
                    .with_run(&format!("caster merge stage {}", id.raw)),
            );
        }
    };
    // The integration HEAD before this merge, still the one the merge was staged on.
    let head = require_base(&repo, &lock)?;
    let stage_again = format!("caster merge stage {}", id.raw);
    let unmerged = repo.unmerged_paths()?;
    if lock.conflict.is_some() || !lock.remaining.is_empty() || !unmerged.is_empty() {
        return Err(CasterError::new(
            ErrorCode::MergeConflict,
            format!(
                "the stage of {} is not complete: resolve its conflicts, then stage again",
                id.raw
            ),
        )
        .with_run(&stage_again));
    }
    if !lock.complete {
        let code = if lock.regen_clean == Some(false) {
            ErrorCode::RegenDirty
        } else {
            ErrorCode::MergeConflict
        };
        return Err(CasterError::new(code, format!("the stage of {} is not complete", id.raw)).with_run(&stage_again));
    }

    // 1. The review: present, every finding decided, and covering exactly the staged work.
    let key = repo.review_key(&id);
    let mut r = load_for(&repo, &key, &id.raw, ErrorCode::ReviewMissing)?;
    let undecided = review::undecided(&r);
    if !undecided.is_empty() {
        let n: Vec<String> = undecided.iter().map(u32::to_string).collect();
        return Err(CasterError::new(
            ErrorCode::ReviewUndecided,
            format!("findings {} of {} are undecided", n.join(", "), id.raw),
        )
        .with_run(&format!("caster review decide {} {} fix", id.raw, undecided[0])));
    }
    if !lock.source.eq_ignore_ascii_case(r.covered()) {
        return Err(CasterError::new(
            ErrorCode::ReviewStale,
            format!(
                "the review of {} covers {}, but {} is staged",
                id.raw,
                sha7(r.covered()),
                sha7(&lock.source)
            ),
        )
        .with_run(&format!("caster merge abort {}", id.raw)));
    }

    // The config committed at the integration HEAD before this merge.
    let trusted = repo.trusted_at(&head)?;
    let verify = verify_command(&trusted.gate.verify);
    if verify.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("[gate] verify is not set in {}:caster.toml", sha7(&head)),
        ));
    }
    let brief_path = format!("{}/{}.md", trusted.paths.briefs.trim_end_matches('/'), id.raw);
    let brief_commit = repo.last_commit_touching(&head, &brief_path)?;
    if trusted.merge.rerun_acceptance && brief_commit.is_none() {
        return Err(CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("the brief {brief_path} is not committed on {}", repo.branch()),
        ));
    }
    let summary = match input.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => one_line(s, 200),
        None => brief_commit
            .as_deref()
            .and_then(|c| brief_title(&repo, c, &brief_path))
            .unwrap_or_else(|| format!("merge {}", id.raw)),
    };
    secrets::guard(&summary)?;

    // The STATUS line and the rendered review, built from HEAD's files so a retried finish writes them once.
    let executor = PRIMARY_EXECUTOR.to_string();
    let (fixed, later) = decision_counts(&r);
    let mut entry = StatusEntry::default();
    entry.date = ctx.now().format("%Y-%m-%d").to_string();
    entry.id = id.raw.clone();
    entry.executor = executor.clone();
    entry.sha7 = sha7(&lock.source);
    entry.summary = summary.clone();
    entry.review_score = score(&r, trusted.review.scale);
    entry.fixed = fixed;
    entry.later = later;
    let status_line = status::line_checked(&entry).map_err(|e| e.into_error(ErrorCode::Internal))?;
    let status_rel = trusted.paths.status.clone();
    let status_text = status::append(&at_head(&repo, &head, &status_rel)?, &status_line);
    if r.r#ref.trim().is_empty() {
        r.r#ref = lock.reference.clone();
    }
    let rendered = if trusted.review.commit_rendered {
        let rel = format!("{}/{key}.md", trusted.paths.reviews.trim_end_matches('/'));
        let md = review::render_md_checked(&r, &trusted.review).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
        Some((rel, md))
    } else {
        None
    };
    // The protected paths and the ratchet again, on everything the commit would carry (a resolution or regen comes
    // after stage).
    let mut rewritten = vec![status_rel.as_str()];
    if let Some((rel, _)) = &rendered {
        rewritten.push(rel.as_str());
    }
    refuse_pending_protected(
        &repo,
        &trusted,
        &id.raw,
        &head,
        &lock.source,
        &rewritten,
        !ctx.plan_only(),
    )?;
    let kind = CommitKind::Merge {
        id: id.clone(),
        executor: Some(executor.clone()),
        source: Some(lock.source.clone()),
    };
    let subject = repo
        .conv
        .subject_at(&kind, &summary, Some(&sha7(&lock.source)), ctx.now().date_naive());
    let trailers = repo.conv.trailers(&kind);

    let mut out = MergeResult::default();
    out.id = id.raw.clone();
    out.subject = subject.clone();
    out.status_line = status_line;
    out.rendered_review = rendered.as_ref().map(|(rel, _)| rel.clone());
    if ctx.plan_only() {
        return Ok(out);
    }
    write_file(&repo.dir, &status_rel, &status_text)?;
    if let Some((rel, md)) = &rendered {
        write_file(&repo.dir, rel, md)?;
    }
    repo.add_all()?;

    // 2. The acceptance lines, from the brief committed on the integration branch.
    if trusted.merge.rerun_acceptance
        && let Some(commit) = &brief_commit
    {
        let acc = ctx.providers.gate.accept(ctx, &id, &repo.dir, commit)?;
        if !acc.ok {
            let failed: Vec<String> = acc
                .runs
                .iter()
                .filter(|run| !run.ok)
                .map(|run| one_line(&run.check.text, 80))
                .collect();
            return Err(CasterError::new(
                ErrorCode::AcceptanceFailed,
                format!(
                    "the acceptance of {} failed: {}",
                    id.raw,
                    if failed.is_empty() {
                        "no line passed".to_string()
                    } else {
                        failed.join("; ")
                    }
                ),
            ));
        }
        out.acceptance = Some(acc);
    }

    // 3. The gate, with verify from the integration HEAD before this merge.
    // A failed gate is GATE_FAILED with its step and kept log (caster-flow's gate); the slice is named here.
    let gate = ctx
        .providers
        .gate
        .run(ctx, &repo.dir, GateMode::Full, &verify)
        .map_err(|mut e| {
            if e.code == ErrorCode::GateFailed {
                e.message = format!("on the merged tree of {}: {}", id.raw, e.message);
            }
            e
        })?;
    if gate.result != GateResult::Pass {
        return Err(CasterError::new(
            ErrorCode::GateFailed,
            format!("the gate failed on the merged tree of {}", id.raw),
        )
        .with_run("caster gate run --explain"));
    }
    out.gate = Some(gate);

    // 4. The merge commit, through the main root's hooks.
    let hooks = repo.main_root().join(trusted.git.hooks_path.trim());
    let sha = repo.git.commit(&subject, "", &trailers, &hooks)?;
    out.sha = sha.clone();

    // 5. `merged`, and the merge lock released.
    let mut ev = MergedEvent::default();
    ev.id = id.raw.clone();
    ev.sha = sha;
    ev.source = Some(lock.source.clone());
    ev.executor = Some(executor);
    let held = opsfs::lock(repo.ops_dir())?;
    repo.record_held(&held, "merge.finish", Event::Merged(ev))?;
    remove_lock(&held, repo.ops_dir())?;
    Ok(out)
}

/// `merge abort <ID>`: drops the staged merge (every staged and unstaged change of the integration worktree)
/// and releases the merge lock. Nothing staged for the slice is not an error: `restored` is false. Refused in an
/// engine step's session, as [`stage`] is.
pub fn abort(ctx: &Ctx, input: MergeAbortInput) -> Result<MergeAbort, CasterError> {
    caster_op::refuse_engine_step(&ctx.env, "merge abort")?;
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    let mut out = MergeAbort::default();
    out.id = id.raw.clone();
    match read_lock(repo.ops_dir())? {
        None => return Ok(out),
        Some(l) if l.engine.is_some() => {
            return Err(usage(format!(
                "{} holds the merge lock, not a merge of {}; it ends by itself, and the engine's next start finishes \
                 or undoes one an engine left",
                held_by(&l),
                id.raw
            )));
        }
        Some(l) if l.id != id.raw => {
            return Err(usage(format!(
                "the staged merge is {}'s, not {}'s; run caster merge abort {}",
                l.id, id.raw, l.id
            )));
        }
        Some(_) => {}
    }
    if ctx.plan_only() {
        return Ok(out);
    }
    repo.require_on_integration()?;
    restore(&repo)?;
    let held = opsfs::lock(repo.ops_dir())?;
    remove_lock(&held, repo.ops_dir())?;
    out.restored = repo.git.dirty()? == 0;
    Ok(out)
}

// ───────────────────────────── engine commits (docs/design/specialists.md §3.4, §7.5)

/// The `Caster-Stage` trailer of an engine commit.
pub const ENGINE_STAGE: &str = "engine";

/// One commit the engine makes on the integration branch from its own process (docs/design/specialists.md §3.4): its
/// kind, the owner act it carries out (the act's `ts`; empty for debt, which follows a first exam's merge), its
/// subject line and the files it writes, each a repository path and its bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineCommit {
    pub kind: EngineCommitKind,
    pub act: String,
    pub subject: String,
    pub files: Vec<(String, Vec<u8>)>,
}

/// The kind as the ledger writes it.
fn kind_word(k: EngineCommitKind) -> &'static str {
    match k {
        EngineCommitKind::Notes => "notes",
        EngineCommitKind::KnownBad => "known_bad",
        EngineCommitKind::Golden => "golden",
        EngineCommitKind::Debt => "debt",
        EngineCommitKind::Remeasure => "remeasure",
        _ => "other",
    }
}

/// Whether an engine commit of `kind` may write the repository path `path` under `cfg`, the integration head's
/// config, spelled exactly (`<id>` as `caster.toml` writes it): a specialist's `proof/debt.toml` for debt; for a
/// re-measure (specialists §6.5) its `proof/env.toml`, its `proof/exam.toml` (whose content [`engine_commit`] holds to
/// the noise-floor citations) and a file under one of its golden directories, `proof/golden/<dir>/...`, each part
/// plain (`caster_core::proof::plain_path`). Every other kind writes nothing yet: each later change opens its own
/// paths.
pub fn engine_path_ok(cfg: &ProjectConfig, kind: EngineCommitKind, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    match (kind, parts.as_slice()) {
        (EngineCommitKind::Debt, ["specialists", id, "proof", "debt.toml"]) => cfg.specialists.contains_key(*id),
        (EngineCommitKind::Remeasure, ["specialists", id, "proof", "env.toml" | "exam.toml"]) => {
            cfg.specialists.contains_key(*id)
        }
        (EngineCommitKind::Remeasure, ["specialists", id, "proof", "golden", _dir, _file, ..]) => {
            cfg.specialists.contains_key(*id) && caster_core::proof::plain_path(path).is_ok()
        }
        _ => false,
    }
}

/// Why the files of a re-measure commit (specialists §6.5) may not land on the integration head `head`, or `None`:
/// an exam that differs from the head's in anything but its thresholds' `noise_floor` citations (thresholds never
/// move), an exam or a record (`env.toml`) that does not parse, or a golden file the head does not hold (a re-measure
/// captures existing goldens again, it adds none).
fn remeasure_problem(repo: &Repo, head: &str, c: &EngineCommit) -> Result<Option<String>, CasterError> {
    for (path, bytes) in &c.files {
        let text = || String::from_utf8_lossy(bytes).into_owned();
        if path.ends_with("/proof/exam.toml") {
            let Some(old) = repo.git.show_file(head, path)? else {
                return Ok(Some(format!("{path} is not a file at {}", sha7(head))));
            };
            let (Ok(old), Ok(new)) = (caster_formats::exam::parse(&old), caster_formats::exam::parse(&text())) else {
                return Ok(Some(format!("{path} does not parse, at {} or as written", sha7(head))));
            };
            if !citations_only(&old, &new) {
                return Ok(Some(format!(
                    "{path} would change more than its noise-floor citations: thresholds never move"
                )));
            }
        } else if path.ends_with("/proof/env.toml") {
            if caster_formats::exam::parse_env(&text()).is_err() {
                return Ok(Some(format!("{path} does not parse")));
            }
        } else if repo.git.show_bytes(head, path)?.is_none() {
            return Ok(Some(format!(
                "{path} is no golden at {}: a re-measure captures goldens again, it adds none",
                sha7(head)
            )));
        }
    }
    Ok(None)
}

/// Whether two exams are the same but for their thresholds' `noise_floor` citations.
pub fn citations_only(old: &caster_contracts::proof::Exam, new: &caster_contracts::proof::Exam) -> bool {
    let bare = |e: &caster_contracts::proof::Exam| {
        let mut e = e.clone();
        for item in e.items.values_mut() {
            for t in item.threshold.values_mut() {
                t.noise_floor = None;
            }
        }
        e
    };
    bare(old) == bare(new)
}

/// Makes an engine commit `c` in the integration worktree, through the commit path of `merge finish` (docs/design/
/// specialists.md §3.4, §7.5): under the merge lock ([`MergeLock::engine`]), refused while a merge is staged or the
/// worktree holds any change, its files checked against [`engine_path_ok`] under the integration head's config, the
/// gate run on the staged tree with `verify` from the integration head, then the commit through the main root's hooks
/// with `Caster-Stage: engine`, and `engine.committed {sha, commit_kind, act}` recorded by the engine. Returns the
/// commit's SHA. On any refusal after the lock is taken, the files are put back as the integration head holds them
/// and the lock is released. Not an op: no CLI or MCP tool reaches it, and an engine step's session is refused.
/// A lock an earlier engine left is resolved first ([`engine_commit_recover`]).
pub fn engine_commit(ctx: &Ctx, c: &EngineCommit) -> Result<String, CasterError> {
    caster_op::refuse_engine_step(&ctx.env, "an engine commit")?;
    let repo = Repo::open(ctx)?;
    repo.require_on_integration()?;
    repo.refuse_replace_refs("an engine commit")?;
    recover_engine_lock(&repo)?;
    if c.files.is_empty() {
        return Err(usage("an engine commit writes at least one file"));
    }
    if matches!(c.kind, EngineCommitKind::Other) {
        return Err(usage("an engine commit names a kind engine.committed knows"));
    }
    let head = repo.git.head()?;
    let trusted = repo.trusted_at(&head)?;
    let mut paths: Vec<String> = Vec::new();
    for (p, _) in &c.files {
        if !engine_path_ok(&trusted, c.kind, p) || paths.contains(p) {
            return Err(CasterError::new(
                ErrorCode::PolicyDenied,
                format!(
                    "an engine commit of {} does not write {}",
                    kind_word(c.kind),
                    one_line(p, 120)
                ),
            ));
        }
        paths.push(p.clone());
    }
    if c.kind == EngineCommitKind::Remeasure
        && let Some(why) = remeasure_problem(&repo, &head, c)?
    {
        return Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!(
                "an engine commit of remeasure does not write it: {}",
                one_line(&why, 200)
            ),
        ));
    }
    let subject = one_line(&c.subject, 200);
    if subject.trim().is_empty() {
        return Err(usage("an engine commit needs a subject"));
    }
    secrets::guard(&subject)?;
    let verify = verify_command(&trusted.gate.verify);
    if verify.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("[gate] verify is not set in {}:caster.toml", sha7(&head)),
        ));
    }
    let lock = MergeLock {
        dir: repo.dir.display().to_string(),
        base: head.clone(),
        staged_at: ctx.now(),
        engine: Some(EngineLock {
            kind: c.kind,
            act: c.act.clone(),
            paths: paths.clone(),
        }),
        ..MergeLock::default()
    };
    {
        let held = opsfs::lock(repo.ops_dir())?;
        if let Some(other) = read_lock(repo.ops_dir())? {
            return Err(staged_elsewhere(&other));
        }
        // Clean, checked where a merge's stage checks for the lock: no stage can begin between the two.
        let dirty = repo.git.dirty()?;
        if dirty > 0 {
            return Err(CasterError::new(
                ErrorCode::DirtyTree,
                format!(
                    "the integration worktree {} has {dirty} changed path{}; the engine commits only on a clean one",
                    repo.dir.display(),
                    if dirty == 1 { "" } else { "s" }
                ),
            ));
        }
        write_lock(&held, repo.ops_dir(), &lock)?;
    }
    match commit_files(ctx, &repo, c, &paths, &subject, &trusted, &verify) {
        Ok(sha) => {
            let held = opsfs::lock(repo.ops_dir())?;
            record_engine_commit(&repo, &held, &sha, c.kind, &c.act)?;
            remove_lock(&held, repo.ops_dir())?;
            Ok(sha)
        }
        Err(e) => {
            let back = put_back(&repo, &head, &paths);
            let held = opsfs::lock(repo.ops_dir())?;
            remove_lock(&held, repo.ops_dir())?;
            match back {
                Ok(()) => Err(e),
                Err(b) => Err(CasterError::new(
                    e.code,
                    format!("{}; and its files could not be put back: {}", e.message, b.message),
                )),
            }
        }
    }
}

/// Writes `c`'s files, stages exactly them, runs the gate on the staged tree and commits through the hooks.
fn commit_files(
    ctx: &Ctx,
    repo: &Repo,
    c: &EngineCommit,
    paths: &[String],
    subject: &str,
    trusted: &ProjectConfig,
    verify: &str,
) -> Result<String, CasterError> {
    for (rel, bytes) in &c.files {
        let path = no_link(repo, rel)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot create {}: {}", parent.display(), e.kind()),
                )
            })?;
        }
        atomic_write(&path, bytes)?;
    }
    let mut add: Vec<&str> = vec!["--literal-pathspecs", "add", "--"];
    add.extend(paths.iter().map(String::as_str));
    repo.git_text(&add)?;
    let mut staged = repo.git.staged_paths()?;
    staged.sort();
    let mut want = paths.to_vec();
    want.sort();
    if staged.is_empty() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            "the engine commit changes nothing: the integration head already holds its files",
        ));
    }
    if staged.iter().any(|s| !want.contains(s)) {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "other changes were staged in the integration worktree ({}); nothing was committed",
                one_line(&staged.join(", "), 160)
            ),
        ));
    }
    let gate = ctx
        .providers
        .gate
        .run(ctx, &repo.dir, GateMode::Full, verify)
        .map_err(|mut e| {
            if e.code == ErrorCode::GateFailed {
                e.message = format!("on the engine's commit of {}: {}", kind_word(c.kind), e.message);
            }
            e
        })?;
    if gate.result != GateResult::Pass {
        return Err(CasterError::new(
            ErrorCode::GateFailed,
            format!("the gate failed on the engine's commit of {}", kind_word(c.kind)),
        )
        .with_run("caster gate run --explain"));
    }
    let hooks = repo.main_root().join(trusted.git.hooks_path.trim());
    let trailers = vec![(TRAILER_STAGE.to_string(), ENGINE_STAGE.to_string())];
    repo.git.commit(subject, "", &trailers, &hooks)
}

/// The integration worktree's file `rel`, refused (`POLICY_DENIED`) when a link (a symbolic link, a junction, any
/// reparse point) stands on the way to it or is it, so an engine commit never writes outside the worktree through one
/// a commit brought; or when it is there and is no regular file.
fn no_link(repo: &Repo, rel: &str) -> Result<PathBuf, CasterError> {
    let path = repo.dir.join(rel);
    let refused = |why: &str| {
        CasterError::new(
            ErrorCode::PolicyDenied,
            format!("an engine commit does not write {}: {why}", one_line(rel, 120)),
        )
    };
    if let Some(link) = caster_io::fsx::link_below(&repo.dir, &path) {
        return Err(refused(&format!("{} is a link", link.display())));
    }
    match std::fs::symlink_metadata(&path) {
        Ok(m) if !m.is_file() => Err(refused("it is there and is no regular file")),
        _ => Ok(path),
    }
}

/// Puts `paths` back as commit `head` holds them, in the index and the worktree (a file it does not hold is removed).
fn put_back(repo: &Repo, head: &str, paths: &[String]) -> Result<(), CasterError> {
    let mut reset: Vec<&str> = vec!["--literal-pathspecs", "reset", "-q", head, "--"];
    reset.extend(paths.iter().map(String::as_str));
    repo.git_text(&reset)?;
    for rel in paths {
        // A link on the way was never written through: there is nothing to put back there.
        let Ok(path) = no_link(repo, rel) else {
            continue;
        };
        match repo.git.show_bytes(head, rel)? {
            Some(bytes) => atomic_write(&path, &bytes)?,
            None => match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(CasterError::new(
                        ErrorCode::Io,
                        format!("cannot remove {}: {}", path.display(), e.kind()),
                    ));
                }
            },
        }
    }
    Ok(())
}

/// Appends `engine.committed {sha, commit_kind, act}` as the engine's line, under the held ops-dir lock.
fn record_engine_commit(
    repo: &Repo,
    held: &OpsLock,
    sha: &str,
    kind: EngineCommitKind,
    act: &str,
) -> Result<(), CasterError> {
    let mut ev = EngineCommitted::default();
    ev.sha = sha.to_string();
    ev.commit_kind = kind;
    ev.act = act.to_string();
    let line = LedgerLine::new(repo.ctx.now(), Source::engine(), Event::EngineCommitted(ev));
    repo.ledger()?.append_line_held(held, &line)
}

/// Resolves a merge lock an earlier engine's commit left (it ended between taking the lock and releasing it): when
/// the first commit after the lock's base on the integration branch's first-parent line is one with `Caster-Stage:
/// engine` whose parent is the base, the commit landed and only its record may be missing, so `engine.committed` is
/// recorded for it (once); otherwise its files are put back as HEAD holds them. Then the lock is released. Returns
/// whether there was one. A merge lock of a slice is left as it is. Called by the engine at its start and before each
/// of its commits.
pub fn engine_commit_recover(ctx: &Ctx) -> Result<bool, CasterError> {
    let repo = Repo::open(ctx)?;
    recover_engine_lock(&repo)
}

fn recover_engine_lock(repo: &Repo) -> Result<bool, CasterError> {
    let Some(lock) = read_lock(repo.ops_dir())? else {
        return Ok(false);
    };
    let Some(e) = lock.engine.clone() else {
        return Ok(false);
    };
    repo.require_on_integration()?;
    let head = repo.git.head()?;
    let base = lock.base.trim();
    // The commit right after the base on the first-parent line, when the base is an ancestor of HEAD.
    let next = if base.is_empty() || head.eq_ignore_ascii_case(base) {
        None
    } else {
        repo.git_text(&["rev-list", "--first-parent", "--reverse", &format!("{base}..{head}")])
            .ok()
            .and_then(|out| out.lines().next().map(|l| l.trim().to_string()))
            .filter(|c| !c.is_empty())
    };
    let landed = next.filter(|c| {
        repo.git_text(&["rev-parse", "--verify", "--quiet", &format!("{c}^1")])
            .is_ok_and(|p| p.trim().eq_ignore_ascii_case(base))
            && repo
                .git_text(&["log", "-1", "--format=%(trailers:key=Caster-Stage,valueonly)", c])
                .is_ok_and(|t| t.lines().any(|l| l.trim() == ENGINE_STAGE))
    });
    let held = opsfs::lock(repo.ops_dir())?;
    if let Some(sha) = landed {
        let mut f = caster_io::ledger::Filter::default();
        f.kinds = vec!["engine.committed".into()];
        let recorded = repo
            .events(&f)?
            .iter()
            .any(|l| matches!(&l.event, Event::EngineCommitted(c) if c.sha.eq_ignore_ascii_case(&sha)));
        if !recorded {
            record_engine_commit(repo, &held, &sha, e.kind, &e.act)?;
        }
    } else {
        // Not landed: its files go back as HEAD holds them, whatever came after the base.
        put_back(repo, &head, &e.paths)?;
    }
    remove_lock(&held, repo.ops_dir())?;
    Ok(true)
}
