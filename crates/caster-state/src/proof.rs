//! The proof step's view of a project (docs/design/specialists.md §7.3): the receipts that count, and the built
//! slices whose proof is due. `next` ranks a `proof` action from it, and the engine builds the step's job from the
//! same view, so the two never select differently.
//!
//! - **Inputs, all at the integration head.** The exams that parse there (`specialists/<id>/proof/exam.toml`, by
//!   directory), the config committed there, every path of the slice's diff (`caster_io::gitx::Git::slice_paths`:
//!   both sides of a rename, the merge's own reading), the plan entry's class and `rebaseline` items, and the
//!   brief's `proof:` lines, as committed on the integration branch. A project with no exam at its integration head
//!   reads nothing more and has no proof step.
//! - **Due.** A slice built or reviewed (not merged, rejected or cut) whose selection ([`caster_core::proof::select`])
//!   is not empty and whose lane head has no receipt that stands: none for the pair (lane head, integration head),
//!   and none of an older integration head that still stands (`caster_core::proof::stale`, the merge's
//!   `PROOF_STALE` rule: nothing the integration branch changed since touches what its runs depend on, and the
//!   selection runs nothing it did not). A fix commit moves the lane head, and a merge into the integration branch
//!   that touches what the proof depends on makes it due again; then only the proof runs (no lane commit, no review).
//!   A slice whose diff changes exam data (an exam, a rubric, mutant specs, a golden or a known-bad) or an instrument
//!   path, with no kill table that counts for its lane head on the integration head ([`KillTables::for_pair`]), is
//!   due too ([`Due::kill`], §7.6): its proof step runs the kill table, with or without a selection, and again after
//!   the integration head moves.
//! - **Instruments after the Allow** (SP17.b, §7.6). A slice whose diff changes an instrument path is not due at all,
//!   neither its proof nor its kill table, until the owner's Allow binds its lane head
//!   ([`instruments_allowed`], `caster_core::owner::allowed_protected`: an Allow for those paths bound to the slice's
//!   latest protected refusal of that commit). Its review and merge go on, so the merge records the refusal the
//!   owner answers. Then both run with its instruments ([`Due::instruments`]), and the engine checks the Allow again
//!   when the job starts.
//! - **Held** (SP14.c). An exam at the integration head that cannot be used (no exam to the readers, or lint
//!   findings against the config committed there: `caster_core::proof::unusable`) guards the work of its front and
//!   its items (`caster_core::proof::Unusable::guards`). A slice whose work it guards is held, never due: its review
//!   and merge wait, `next` raises one owner card per such exam, and the merge refuses it (`EXAM_INVALID`). The engine
//!   runs no item of such an exam.
//! - **Receipts.** A `proof.ran` line counts only when its `step` names a done proof step record of the same slice
//!   that measured the same lane head and integration head and holds the line's digest ([`Receipts::index`],
//!   [`receipt_digest`], in `caster_io::receipts`, which the merge reads too): lane code can append a line to the
//!   ledger (§7.9), so a line it appends under a real step's name with other content does not count.
//! - **Fails closed.** A slice whose selection cannot be read (git fails) is due with the reason ([`Due::error`]): its
//!   proof step fails with it, and its review and merge wait. The merge judges the same receipts again and refuses
//!   without a passing one (`PROOF_MISSING`, `PROOF_STALE`, `caster-merge`'s `proof`).
//! - **The reads (§9.3).** `caster proof show` lists the same receipts that count, and `caster evidence file` reads
//!   one evidence file only through a counted receipt's run and its manifest, refusing any link or reparse point on
//!   the way. Both are withheld from reviewers by op name (`caster_hooks::REVIEWER_WITHHELD`, R-REV-01): a review
//!   reads the engine's staged copy, never the ops dir.

use crate::Evidence;
use crate::paths::{git_env, integration_dir};
use crate::{SliceState, derive::sha7};
use caster_contracts::config::{ProjectConfig, ProofSection};
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::proof::{EvidenceManifest, Exam};
use caster_contracts::state::{EvidenceFileOutput, Flag, ProofShow, ProofShowItem, ProofShowReceipt, Stage};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, is_specialist_id};
use caster_formats::exam::{EXAM_MAX_BYTES, exam_path};
use caster_io::gitx::Git;
use caster_op::Ctx;
use std::collections::BTreeMap;

pub use caster_core::proof::{
    INSTRUMENT_EXTENSIONS, ProofLine, Reason, RefusedLine, SelectedRun, Selection, Unusable, kill_table_dir, meets,
    select, threshold_value, threshold_words,
};

/// The directory of every specialist at the root of a project.
const SPECIALISTS: &str = "specialists";

/// The receipts that count and the digest a proof step record keeps of its receipt: one reading for `next`, the
/// engine and the merge (`caster_io::receipts`).
pub use caster_io::receipts::{Blocked, KillTables, Receipts, Standing, blocked, kill_table_digest, receipt_digest};

/// The title of a block's owner card: the slice and the first lane head of the block, so a block lifted by a passing
/// receipt and come back is a new card, and one block is one card.
pub fn blocked_title(b: &Blocked) -> String {
    let first: String = b.heads.first().map_or("", String::as_str).chars().take(8).collect();
    format!("{} is blocked: its proof failed in two rounds since {first}", b.id)
}

/// Raises the owner card of block `b` (the engine's, once per block: [`Blocked::carded`]): a question titled
/// [`blocked_title`] under the slice's specialist, recorded `ask.added` with the engine's source.
pub fn raise_card(ctx: &Ctx, b: &Blocked) -> Result<caster_contracts::owner::AskAdd, caster_contracts::CasterError> {
    crate::owner::ask_blocked(ctx, b)
}

/// The block of every slice flagged [`Flag::Blocked`] (not merged), with whether the engine raised its card: a
/// question of the questions file, or an `ask.added` line the engine wrote, whose title is [`blocked_title`] and
/// whose `blocks` names the slice (the file too, so a card whose ledger line failed after the file was written is
/// not raised twice). Lane code can write either (§7.9) and so keep the card from being raised; the flag and
/// `next`'s owner action stay.
pub(crate) fn blocks(
    slices: &[SliceState],
    receipts: &Receipts,
    ledger: &[LedgerLine],
    questions: &[caster_contracts::owner::Question],
) -> Vec<Blocked> {
    slices
        .iter()
        .filter(|s| s.row.flags.contains(&Flag::Blocked))
        .filter_map(|s| blocked(&s.id.raw, receipts.of(&s.id.raw)))
        .map(|mut b| {
            let title = blocked_title(&b);
            let names = |blocks: &[String]| blocks.iter().any(|x| x.trim() == b.id);
            b.carded = questions.iter().any(|q| q.title.trim() == title && names(&q.blocks))
                || ledger.iter().any(|l| {
                    l.src.engine == Some(true)
                        && matches!(&l.event, Event::AskAdded(a) if a.title == title && names(&a.blocks))
                });
            b
        })
        .collect()
}

/// A slice whose proof step is due.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Due {
    /// The lane head to measure, a full SHA.
    pub lane_head: String,
    /// What runs ([`select`]): never empty unless [`Due::kill`] is set (only the kill table runs), or
    /// [`Due::error`] says why it could not be read.
    pub selection: Selection,
    /// The step also runs the kill table of the slice's candidate exams (specialists §7.6): its diff changes an exam,
    /// a rubric, mutant specs, a golden or a known-bad ([`caster_core::proof::kill_table_dir`]) and no instrument
    /// path, and no table counts for its lane head on the integration head yet ([`KillTables::for_pair`]); or it
    /// changes an instrument path the owner allowed ([`Due::instruments`]).
    pub kill: bool,
    /// The instrument paths the slice changes, when the owner's Allow binds its lane head ([`instruments_allowed`]):
    /// its proof and its kill table run with the subject's instruments (SP17.b). Empty for any other slice.
    pub instruments: Vec<String>,
    /// Why the selection could not be read (`<CODE>: <message>`), else empty: the step fails with it.
    pub error: String,
}

/// What `next` and the engine read of the proof: the integration head (a full SHA), its `[proof]` and exams, and the
/// slices whose proof is due, by ID. Empty for a project with no exam at its integration head.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ProofView {
    pub integration: String,
    pub proof: ProofSection,
    pub exams: BTreeMap<String, Exam>,
    pub due: BTreeMap<String, Due>,
    /// The exams at the integration head that cannot be used (`caster_core::proof::unusable`, `EXAM_INVALID`), by
    /// specialist: the engine runs none of their items, and the merge refuses the work they guard.
    pub invalid: BTreeMap<String, Unusable>,
    /// The built or reviewed slices whose work an exam of [`ProofView::invalid`] guards, by ID, each with those
    /// specialists: no proof, review or merge of theirs ranks until the owner fixes the exam or `caster.toml`, and
    /// `next` raises one owner card per such exam.
    pub held: BTreeMap<String, Vec<String>>,
    /// The machine leases the exams name at each other integration head a proof job under way measures, by that head
    /// ([`leases_at`]): what such a job may hold once the integration head moved (specialists §8).
    pub leases_at: BTreeMap<String, std::collections::BTreeSet<String>>,
}

impl ProofView {
    /// The `why` of a slice's proof action: the pair and the runs, so a new lane head or integration head is a new
    /// action whose attempts count afresh.
    pub fn why(&self, id: &str) -> Option<String> {
        let d = self.due.get(id)?;
        if !d.error.is_empty() {
            return Some(format!(
                "lane at {} on {}: the proof's selection cannot be read: {}",
                sha7(&d.lane_head),
                sha7(&self.integration),
                d.error
            ));
        }
        let n = d.selection.runs.len() + d.selection.refused.len();
        let runs = if n == 1 { "run" } else { "runs" };
        let what = match (n, d.kill) {
            (0, _) => "the kill table of its exam changes, none ran".to_string(),
            (_, true) => format!("{n} proof {runs} and the kill table of its exam changes, no receipt"),
            _ => format!("{n} proof {runs}, no receipt"),
        };
        let what = if d.instruments.is_empty() {
            what
        } else {
            format!("{what}, with the instruments the owner allowed")
        };
        Some(format!(
            "lane at {} on {}: {what}",
            sha7(&d.lane_head),
            sha7(&self.integration)
        ))
    }
}

/// The usable exams at `rev`, by specialist ID: the rules of `caster_flow::exam::exam_at` (SP10.c), which this
/// crate cannot call (caster-flow sits above it), applied to every specialist directory. An exam is a regular file
/// at exactly [`exam_path`] under a directory whose name is a specialist ID, of at most [`EXAM_MAX_BYTES`], that
/// parses strictly; a link, a directory, a larger file or one that does not parse is no exam (the merge refuses it,
/// `EXAM_INVALID`). caster-engine's tests hold the two readers to the same answer.
pub fn exams_at(git: &Git, rev: &str) -> Result<BTreeMap<String, Exam>, caster_contracts::CasterError> {
    Ok(exams_read_at(git, rev)?
        .into_iter()
        .filter_map(|(id, read)| read.ok().map(|exam| (id, exam)))
        .collect())
}

/// Every exam at `rev` as [`exams_at`] reads it, by specialist ID: the parse of each usable one, and for an entry at
/// exactly [`exam_path`] that is no exam, why (not a regular file, too large, not parsing): what
/// `caster_core::proof::unusable` judges, with the lint, as an exam that cannot be used (`EXAM_INVALID`). A directory
/// whose name is no specialist ID, or that is not a directory, holds no exam. The merge's `exams_read_at` has the same
/// rules and words; caster-engine's tests hold the two to one answer.
pub fn exams_read_at(
    git: &Git,
    rev: &str,
) -> Result<BTreeMap<String, Result<Exam, String>>, caster_contracts::CasterError> {
    let mut out = BTreeMap::new();
    for dir in git.children(rev, SPECIALISTS)? {
        let Some(id) = dir.path.strip_prefix("specialists/").filter(|id| is_specialist_id(id)) else {
            continue;
        };
        if dir.mode != "040000" {
            continue;
        }
        let path = exam_path(id);
        let Some(entry) = git
            .children(rev, &format!("{SPECIALISTS}/{id}/proof"))?
            .into_iter()
            .find(|e| e.path == path)
        else {
            continue;
        };
        let read = if !matches!(entry.mode.as_str(), "100644" | "100755") {
            Err("is not a regular file: a link, a directory or a submodule".to_string())
        } else if !entry.size.is_some_and(|n| n <= EXAM_MAX_BYTES) {
            Err(format!("is over {EXAM_MAX_BYTES} bytes"))
        } else {
            match git.show_file(rev, &path)? {
                Some(text) => caster_formats::exam::parse(&text).map_err(|e| format!("does not parse: {e}")),
                None => Err("cannot be read".to_string()),
            }
        };
        out.insert(id.to_string(), read);
    }
    Ok(out)
}

/// The `proof:` lines of a brief's acceptance block, as the brief lint reads them (BR010): a line that does not read
/// is kept whole as its item, so the selection refuses it and the engine records it `missing`, never drops it
/// (`caster_formats::brief::proof_lines`, which the merge reads too). A brief that does not parse has no lines.
pub fn brief_lines(text: &str) -> Vec<ProofLine> {
    caster_formats::brief::proof_lines(text)
        .into_iter()
        .map(|l| ProofLine {
            item: l.item,
            values: l.values,
        })
        .collect()
}

/// The slice's selection at the pair ([`select`]): the integration head's exams and config, the diff's paths, the
/// plan entry's class and `rebaseline` items, and the brief's `proof:` lines as committed at `integration`.
pub fn selection_of(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    integration: &str,
    lane_head: &str,
    slice: &SliceState,
) -> Result<Selection, caster_contracts::CasterError> {
    let paths = git.slice_paths(integration, lane_head)?;
    selection_over(git, cfg, exams, integration, &paths, slice)
}

/// [`selection_of`] over the slice's diff `paths`, read once by the caller.
fn selection_over(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    integration: &str,
    paths: &[String],
    slice: &SliceState,
) -> Result<Selection, caster_contracts::CasterError> {
    let class = slice.facts.planned.as_ref().map_or("", |p| p.class.as_str());
    let rebaseline = slice
        .facts
        .planned
        .as_ref()
        .map_or(&[][..], |p| p.rebaseline.as_slice());
    let lines = brief_at(git, cfg, integration, slice)?;
    Ok(select(cfg, exams, paths, class, rebaseline, &lines))
}

/// Whether a slice whose diff is `paths` needs a kill table (specialists §7.6): it changes exam data
/// ([`caster_core::proof::kill_table_dir`]), or an instrument path of `cfg` in a project with specialists, whose table
/// then covers every specialist with an exam. One that changes an instrument path gets it, and its proof, only once
/// the owner's Allow binds its lane head ([`instruments_allowed`], SP17.b); the merge's `RATCHET` asks for the same
/// table.
pub fn kill_needed(cfg: &ProjectConfig, paths: &[String]) -> bool {
    paths.iter().any(|p| caster_core::proof::kill_table_dir(p).is_some())
        || (!cfg.specialists.is_empty() && !caster_core::proof::instrument_changes(cfg, paths).is_empty())
}

/// The paths of `paths` under the `instrument_paths` of `proof` (`caster_core::proof::instrument_changes`'s reading: a
/// glob that does not compile holds every path).
pub fn under_instruments(proof: &ProofSection, paths: &[String]) -> Vec<String> {
    let mut cfg = ProjectConfig::default();
    cfg.proof = proof.clone();
    caster_core::proof::instrument_changes(&cfg, paths)
}

/// Whether the owner's Allow binds the instrument changes `instruments` of slice `id` at its lane head `lane_head`
/// (SP17.b, lock 3 of specialists §7.7): `caster_core::owner::allowed_protected` over the owner acts and the
/// `merge.refused` lines of `events`, with the instrument globs of `proof` (the integration head's `[proof]`). Only
/// then does a proof or a kill table run the slice's instruments; a lane head that moves needs a new refusal and a new
/// Allow. A glob that does not compile allows nothing.
pub fn instruments_allowed(
    events: &[LedgerLine],
    proof: &ProofSection,
    id: &str,
    instruments: &[String],
    lane_head: &str,
) -> bool {
    let mut cfg = ProjectConfig::default();
    cfg.proof = proof.clone();
    match caster_core::config::CharterScope::of(&cfg) {
        Ok(scope) => {
            !instruments.is_empty()
                && instruments.iter().all(|p| scope.holds(p))
                && caster_core::owner::allowed_protected(events, id, instruments, &scope, lane_head)
        }
        Err(_) => false,
    }
}

/// The `proof:` lines of the slice's brief as committed at `integration` ([`brief_lines`]); none without one.
fn brief_at(
    git: &Git,
    cfg: &ProjectConfig,
    integration: &str,
    slice: &SliceState,
) -> Result<Vec<ProofLine>, caster_contracts::CasterError> {
    let brief = format!("{}/{}.md", cfg.paths.briefs.trim_end_matches('/'), slice.id.raw);
    Ok(git
        .show_file(integration, &brief)?
        .map(|t| brief_lines(&t))
        .unwrap_or_default())
}

/// The specialists of `invalid` whose exam at `integration` guards the slice's work at its lane head `lane_head`
/// (`caster_core::proof::Unusable::guards`, the rule of the merge's `EXAM_INVALID` for the integration head's exams):
/// the diff's paths, the plan entry's class and the brief's `proof:` lines committed there. A slice that changes such
/// an exam itself carries a new one, which the merge judges instead: it is not held for the one it replaces.
fn held_by(
    git: &Git,
    cfg: &ProjectConfig,
    invalid: &BTreeMap<String, Unusable>,
    integration: &str,
    lane_head: &str,
    slice: &SliceState,
) -> Result<Vec<String>, caster_contracts::CasterError> {
    // Whether the slice carries the exam goes by git's names (the merge's rule); the guard reads `/` paths.
    let named = git.slice_paths(integration, lane_head)?;
    let carried = |path: &str| named.iter().any(|p| p.trim_start_matches("./") == path);
    let paths: Vec<String> = named
        .iter()
        .map(|p| p.trim_start_matches("./").replace('\\', "/"))
        .collect();
    let class = slice.facts.planned.as_ref().map_or("", |p| p.class.as_str());
    let lines = brief_at(git, cfg, integration, slice)?;
    Ok(invalid
        .iter()
        .filter(|(id, u)| !carried(&exam_path(id)) && u.guards(cfg, id, &paths, class, &lines).is_some())
        .map(|(id, _)| id.clone())
        .collect())
}

/// Whether a receipt of `slice`'s lane head `lane` measured on an older integration head still stands at `head` for
/// `sel` (`caster_core::proof::stale`, the rule of the merge's `PROOF_STALE`): then no proof is due. One the
/// integration head no longer holds never stands.
#[allow(clippy::too_many_arguments)]
fn older_stands(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    receipts: &Receipts,
    slice: &str,
    lane: &str,
    head: &str,
    sel: &Selection,
) -> Result<bool, caster_contracts::CasterError> {
    Ok(match receipts.standing(git, slice, lane, head)? {
        Standing::Older {
            receipt,
            moved: Some(moved),
        } => caster_core::proof::stale(receipt, sel, cfg, exams, &moved).is_empty(),
        _ => false,
    })
}

/// Whether a slice may need a proof: built, or reviewed, and neither rejected nor cut, with a lane head.
fn candidate(s: &SliceState) -> bool {
    matches!(s.row.stage, Stage::Built | Stage::Reviewed)
        && !s.row.flags.contains(&Flag::Rejected)
        && !s.row.flags.contains(&Flag::Cut)
        && s.facts.lane_head.as_deref().is_some_and(|h| !h.is_empty())
}

/// The proof view of the project (module docs). No integration branch, or none that resolves, is no proof: nothing
/// merges without it either. Exams git cannot list, or a slice's selection git cannot read, make the slice due with
/// the reason ([`Due::error`]), never not due. A slice whose work an exam at the integration head that cannot be used
/// guards is held ([`ProofView::held`]), never due: its items cannot run, and the merge refuses it (`EXAM_INVALID`).
/// A slice that changes exam data with no kill table for its lane head is due for the table ([`Due::kill`]), even
/// when nothing is selected or no exam is at the integration head yet (a specialist's first exam).
pub(crate) fn view(ctx: &Ctx, e: &Evidence, slices: &[SliceState], receipts: &Receipts) -> ProofView {
    let mut v = ProofView::default();
    let Ok(p) = ctx.project() else {
        return v;
    };
    if e.integration.head.is_empty() || !slices.iter().any(candidate) {
        return v;
    }
    let Ok(git) = Git::open_with(&integration_dir(p), git_env(&ctx.env)) else {
        return v;
    };
    let Ok(head) = git.rev_parse(&format!("refs/heads/{}", p.config.git.integration_branch)) else {
        return v;
    };
    let read = match exams_read_at(&git, &head) {
        // No exam and no specialist: nothing selects, and no slice can bring exam data the merge would take.
        Ok(x) if x.is_empty() && p.config.specialists.is_empty() => return v,
        Ok(x) => Ok(x),
        Err(e) => Err(format!("{}: {}", e.code.as_str(), e.message)),
    };
    let env = git_env(&ctx.env);
    let cfg = Project::load_from_git_with(&p.main_root, &head, &|c| env.apply(c))
        .map(|p| p.cfg)
        .unwrap_or_else(|_| p.config.clone());
    let exams: Result<BTreeMap<String, Exam>, String> = read.as_ref().map_err(Clone::clone).map(|r| {
        r.iter()
            .filter_map(|(id, x)| x.as_ref().ok().map(|exam| (id.clone(), exam.clone())))
            .collect()
    });
    v.invalid = read
        .as_ref()
        .map(|r| caster_core::proof::unusable(r, &cfg))
        .unwrap_or_default();
    for s in slices.iter().filter(|s| candidate(s)) {
        let lane = s.facts.lane_head.clone().unwrap_or_default();
        let failed = |error: String| Due {
            lane_head: lane.clone(),
            selection: Selection::default(),
            kill: false,
            instruments: Vec::new(),
            error,
        };
        if !v.invalid.is_empty() {
            match held_by(&git, &cfg, &v.invalid, &head, &lane, s) {
                Ok(by) if by.is_empty() => {}
                Ok(by) => {
                    v.held.insert(s.id.raw.clone(), by);
                    continue;
                }
                Err(e) => {
                    v.due
                        .insert(s.id.raw.clone(), failed(format!("{}: {}", e.code.as_str(), e.message)));
                    continue;
                }
            }
        }
        let paths = match git.slice_paths(&head, &lane) {
            Ok(paths) => paths,
            Err(e) => {
                v.due
                    .insert(s.id.raw.clone(), failed(format!("{}: {}", e.code.as_str(), e.message)));
                continue;
            }
        };
        // A change of instruments waits for the owner's Allow of this lane head: no proof and no table before it.
        let instruments = caster_core::proof::instrument_changes(&cfg, &paths);
        if !instruments.is_empty() && !instruments_allowed(&e.ledger, &cfg.proof, &s.id.raw, &instruments, &lane) {
            continue;
        }
        let kill = kill_needed(&cfg, &paths) && e.kill_tables.for_pair(&s.id.raw, &lane, &head).is_none();
        let read = if receipts.for_pair(&s.id.raw, &lane, &head).is_some() {
            Ok(None)
        } else {
            match &exams {
                // No usable exam selects nothing, and the merge needs no receipt then.
                Ok(x) if x.is_empty() => Ok(None),
                Ok(x) => selection_over(&git, &cfg, x, &head, &paths, s)
                    .and_then(|sel| {
                        let stands =
                            !sel.is_empty() && older_stands(&git, &cfg, x, receipts, &s.id.raw, &lane, &head, &sel)?;
                        Ok((!sel.is_empty() && !stands).then_some(sel))
                    })
                    .map_err(|e| format!("{}: {}", e.code.as_str(), e.message)),
                Err(e) => Err(e.clone()),
            }
        };
        let due = match read {
            Ok(None) if !kill => continue,
            Ok(selection) => Due {
                lane_head: lane,
                selection: selection.unwrap_or_default(),
                kill,
                instruments,
                error: String::new(),
            },
            Err(error) => Due {
                lane_head: lane,
                selection: Selection::default(),
                kill,
                instruments,
                error,
            },
        };
        v.due.insert(s.id.raw.clone(), due);
    }
    v.integration = head;
    v.proof = cfg.proof.clone();
    v.exams = exams.unwrap_or_default();
    v
}

/// The machine leases (specialists §8) every exam names at each integration head a proof step under way measures,
/// other than `head`, by that head: a job started before the integration head moved ran the items of the exams there,
/// so [`crate::next::leases`] counts what they name. A head whose exams cannot be read names both leases (it errs
/// toward busy).
pub(crate) fn leases_at(ctx: &Ctx, e: &Evidence, head: &str) -> BTreeMap<String, std::collections::BTreeSet<String>> {
    use caster_contracts::engine::StepKind;
    let revs: std::collections::BTreeSet<&str> = e
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && crate::next::under_way(s))
        .filter_map(|s| s.proof.as_ref())
        .map(|pair| pair.integration.as_str())
        .filter(|rev| !rev.is_empty() && *rev != head)
        .collect();
    if revs.is_empty() {
        return BTreeMap::new();
    }
    let git = ctx
        .project()
        .ok()
        .and_then(|p| Git::open_with(&integration_dir(p), git_env(&ctx.env)).ok());
    revs.into_iter()
        .map(|rev| {
            let leases = match git.as_ref().map(|g| exams_at(g, rev)) {
                Some(Ok(exams)) => exams
                    .values()
                    .flat_map(|x| x.items.values())
                    .filter_map(|item| item.lease.and_then(crate::next::lease_token))
                    .map(str::to_string)
                    .collect(),
                _ => [crate::next::MACHINE_DISPLAY, crate::next::MACHINE_QUIET]
                    .map(str::to_string)
                    .into(),
            };
            (rev.to_string(), leases)
        })
        .collect()
}

// ───────────────────────────── the reads: `proof show` and `evidence file` (§9.3)

/// The evidence of every slice, under the ops dir: `@ops/evidence/<ID>/<subject>/<run>/` (the engine's
/// `caster_engine::proof::EVIDENCE_DIR`).
pub const EVIDENCE_DIR: &str = "evidence";

/// A run's manifest in its evidence directory (the engine's `caster_engine::proof::MANIFEST_FILE`).
pub const MANIFEST_FILE: &str = "manifest.json";

/// The most bytes of a manifest `evidence file` reads.
const MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// A full commit SHA: 40 or 64 lowercase hex digits.
fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One plain path part the engine names an evidence directory by (its `plain_part`): `[A-Za-z0-9._@=-]`, at most
/// 200 characters, starting with a letter or digit, not ending in a dot.
fn plain_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'@' | b'=' | b'-'))
}

/// The name of a receipt run's evidence directory, when its `evidence` is exactly the engine's
/// `evidence/<id>/<subject>/<run>` with plain parts; `None` for any other path, which no read follows.
fn run_dir(id: &str, subject: &str, evidence: &str) -> Option<String> {
    let rest = evidence
        .strip_prefix(EVIDENCE_DIR)?
        .strip_prefix('/')?
        .strip_prefix(id)?
        .strip_prefix('/')?
        .strip_prefix(subject)?
        .strip_prefix('/')?;
    (plain_part(id) && full_sha(subject) && plain_part(rest)).then(|| rest.to_string())
}

/// Whether one part of a manifest file path can name a file in the run's directory on every platform: not empty,
/// `.` or `..`, no separator, drive colon, wildcard or control character, no trailing dot or space (Windows drops
/// them) and no Windows device name (`CON`, `NUL`, `COM1`, ...).
fn file_part_ok(s: &str) -> bool {
    // Windows also drops the spaces before the extension (`NUL .txt` is the device).
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(
                &stem[3..],
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            ));
    !s.is_empty()
        && s.len() <= 255
        && s != "."
        && s != ".."
        && !s.ends_with(['.', ' '])
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        && !device
}

/// A refusal of `evidence file`, its message after the op's name.
fn evidence_refused(code: ErrorCode, why: impl std::fmt::Display) -> CasterError {
    CasterError::new(code, format!("caster evidence file: {why}"))
}

/// `base` joined with the `/`-separated `rel`: `base` and every part on the way read without following them, each a
/// real directory, the last one a regular file when `file`. A link or reparse point anywhere
/// (`caster_io::fsx::is_link`), or a part of another kind, is refused (`POLICY_DENIED`); a part that is not there is
/// not found (`NOT_FOUND`: evidence removed, or never kept).
fn walk(base: &std::path::Path, rel: &str, file: bool) -> Result<std::path::PathBuf, CasterError> {
    let check = |at: &std::path::Path, want_file: bool| {
        let m = std::fs::symlink_metadata(at)
            .map_err(|_| evidence_refused(ErrorCode::NotFound, format!("{} is not there", at.display())))?;
        if caster_io::fsx::is_link(&m) {
            return Err(evidence_refused(
                ErrorCode::PolicyDenied,
                format!("{} is a link or a reparse point", at.display()),
            ));
        }
        if (want_file && !m.is_file()) || (!want_file && !m.is_dir()) {
            let want = if want_file { "a file" } else { "a directory" };
            return Err(evidence_refused(
                ErrorCode::PolicyDenied,
                format!("{} is not {want}", at.display()),
            ));
        }
        Ok(())
    };
    check(base, false)?;
    let parts: Vec<&str> = rel.split('/').collect();
    let mut at = base.to_path_buf();
    for (n, part) in parts.iter().enumerate() {
        at.push(part);
        check(&at, file && n + 1 == parts.len())?;
    }
    Ok(at)
}

/// The text of a `proof show` threshold: the exam item's pass condition at `integration`
/// ([`caster_core::proof::threshold_words`]) with a `threshold_from` bound read there, as the engine judged it;
/// empty when it does not read. `exams` caches each integration head's exams.
fn threshold_at(
    git: Option<&Git>,
    exams: &mut BTreeMap<String, BTreeMap<String, Exam>>,
    integration: &str,
    item: &str,
) -> String {
    let Some(git) = git.filter(|_| full_sha(integration)) else {
        return String::new();
    };
    let at = exams
        .entry(integration.to_string())
        .or_insert_with(|| exams_at(git, integration).unwrap_or_default());
    let Some(def) = item
        .split_once('.')
        .and_then(|(specialist, _)| at.get(specialist))
        .and_then(|x| x.items.get(item))
    else {
        return String::new();
    };
    let from_file = match &def.threshold_from {
        Some(f) => match git.show_file(integration, &f.path) {
            Ok(Some(text)) => threshold_value(&f.path, &text, &f.key).ok(),
            _ => None,
        },
        None => None,
    };
    caster_core::proof::threshold_words(def, from_file).unwrap_or_default()
}

/// `caster proof show`: the receipts of slice `id` that count ([`Receipts::index`] over the ledger of `e` and the
/// step records), newest first, each run with the threshold of the exam at its receipt's integration head and the
/// name of its evidence directory. Git failing leaves the thresholds empty, never the receipts out.
pub(crate) fn show(ctx: &Ctx, e: &Evidence, id: &str) -> Result<ProofShow, CasterError> {
    let p = ctx.project()?;
    let receipts = Receipts::index(&e.ledger, &crate::engine::read_steps(&p.ops_dir));
    let git = Git::open_with(&integration_dir(p), git_env(&ctx.env)).ok();
    let mut exams = BTreeMap::new();
    let mut out = ProofShow::default();
    out.id = id.to_string();
    for (ts, r) in receipts.of_slice(id) {
        let mut v = ProofShowReceipt::default();
        v.ts = ts;
        v.step = r.step.clone();
        v.lane_head = r.lane_head.clone();
        v.integration = r.integration.clone();
        v.subject = r.subject.clone();
        v.label = r.label;
        v.variation = r.variation.clone();
        v.fingerprint = r.fingerprint.clone();
        for it in &r.items {
            let mut i = ProofShowItem::default();
            i.item = it.item.clone();
            i.args = it.args.clone();
            i.result = it.result;
            i.value = it.value;
            i.threshold = threshold_at(git.as_ref(), &mut exams, &r.integration, &it.item);
            i.run = run_dir(id, &r.subject, &it.evidence).unwrap_or_default();
            i.note = it.note.clone();
            v.items.push(i);
        }
        out.receipts.push(v);
    }
    Ok(out)
}

/// `caster evidence file`: one file of a run's evidence (§7.4), by its manifest entry only. `sha` (8 to 64 hex
/// digits) must begin exactly one commit a receipt of `id` that counts measured, `run` name an evidence directory
/// of a run of such a receipt (the newest that has it), and `file` be exactly a path that run's `manifest.json`
/// lists. The manifest must name that receipt's slice, step, commit, item and values, and must not be over the cap
/// (its files not kept); every part from `@ops/evidence/` down to the file must be a real directory or file, never
/// a link or reparse point; the file's size must be the manifest's (and within `[proof] evidence_cap_mb`) and its
/// SHA-256 the manifest's. Returns the bytes and, for the text form, the file as text when it is UTF-8 without NUL.
///
/// What it guards against is a name or a path that reads outside the run's kept files. The ops dir itself is
/// trusted: nothing records a digest of a manifest, so whoever can write the ops dir can write a manifest and the
/// files it lists (§7.9), and a link made between the checks and the read is not seen.
pub(crate) fn evidence_file(
    ctx: &Ctx,
    e: &Evidence,
    id: &str,
    sha: &str,
    run: &str,
    file: &str,
) -> Result<(EvidenceFileOutput, Option<String>), CasterError> {
    let p = ctx.project()?;
    let digits = sha.trim().to_ascii_lowercase();
    if !(8..=64).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(evidence_refused(
            ErrorCode::Usage,
            format!(
                "<SHA> is 8 to 64 hex digits of a commit a run of {id} measured (a receipt's subject in `caster proof \
                 show {id}`)"
            ),
        ));
    }
    let receipts = Receipts::index(&e.ledger, &crate::engine::read_steps(&p.ops_dir));
    let all = receipts.of_slice(id);
    let subjects: std::collections::BTreeSet<&str> = all
        .iter()
        .map(|(_, r)| r.subject.as_str())
        .filter(|s| full_sha(s) && s.starts_with(&digits))
        .collect();
    let subject = match subjects.into_iter().collect::<Vec<_>>().as_slice() {
        [one] => (*one).to_string(),
        [] => {
            return Err(evidence_refused(
                ErrorCode::NotFound,
                format!("no receipt of {id} measured a commit {digits}: `caster proof show {id}` lists them"),
            ));
        }
        _ => {
            return Err(evidence_refused(
                ErrorCode::Usage,
                format!("{digits} begins more than one commit the receipts of {id} measured: give more digits"),
            ));
        }
    };
    let short = &subject[..8];
    let Some((r, it)) = all.iter().filter(|(_, r)| r.subject == subject).find_map(|(_, r)| {
        r.items
            .iter()
            .find(|it| run_dir(id, &subject, &it.evidence).as_deref() == Some(run))
            .map(|it| (*r, it))
    }) else {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("no run {run:?} of {id} at {short} kept evidence: `caster proof show {id}` lists the runs"),
        ));
    };
    let denied = |why: String| evidence_refused(ErrorCode::PolicyDenied, why);
    let bundle = walk(&p.ops_dir.join(EVIDENCE_DIR), &format!("{id}/{subject}/{run}"), false)?;
    let manifest_path = walk(&bundle, MANIFEST_FILE, true)?;
    let text = read_capped(&manifest_path, MANIFEST_MAX_BYTES)?;
    let m: EvidenceManifest = serde_json::from_slice(&text)
        .map_err(|_| denied(format!("the manifest of run {run} at {short} does not parse")))?;
    if m.id != id || m.subject != subject || m.step != r.step || m.item != it.item || m.args != it.args {
        return Err(denied(format!(
            "the manifest of run {run} at {short} is not the one step {} wrote for it",
            r.step
        )));
    }
    if m.over_cap {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("run {run} at {short} was over the evidence cap: only its manifest was kept"),
        ));
    }
    let Some(entry) = m.files.iter().find(|f| f.path == file) else {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("{file:?} is not a file of the manifest of run {run} at {short}"),
        ));
    };
    if !entry.path.split('/').all(file_part_ok) {
        return Err(denied(format!("{file:?} is no plain path under the run's directory")));
    }
    let path = walk(&bundle, &entry.path, true)?;
    // Under the run's directory however the platform resolves it.
    let inside = match (std::fs::canonicalize(&bundle), std::fs::canonicalize(&path)) {
        (Ok(b), Ok(f)) => f.starts_with(&b) && f != b,
        _ => false,
    };
    if !inside {
        return Err(denied(format!("{file:?} leaves the run's directory")));
    }
    let cap = u64::from(p.config.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    if entry.bytes > cap {
        return Err(denied(format!(
            "{file:?} is over the {} MB evidence cap",
            p.config.proof.evidence_cap_mb
        )));
    }
    let bytes = read_capped(&path, entry.bytes)?;
    if bytes.len() as u64 != entry.bytes || caster_io::fsx::sha256_hex(&bytes) != entry.sha256 {
        return Err(denied(format!(
            "{file:?} is not the file the manifest of run {run} at {short} hashed"
        )));
    }
    let mut out = EvidenceFileOutput::default();
    out.id = id.to_string();
    out.subject = subject;
    out.run = run.to_string();
    out.item = it.item.clone();
    out.path = entry.path.clone();
    out.sha256 = entry.sha256.clone();
    out.bytes = entry.bytes;
    out.content_base64 = base64(&bytes);
    let as_text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0'));
    Ok((out, as_text))
}

/// The bytes of the file at `path`, of at most `max` bytes: a larger one is refused (`POLICY_DENIED`) before it is
/// read whole; one that cannot be read is `IO`.
fn read_capped(path: &std::path::Path, max: u64) -> Result<Vec<u8>, CasterError> {
    use std::io::Read as _;
    let unread = || evidence_refused(ErrorCode::Io, format!("{} cannot be read", path.display()));
    let f = std::fs::File::open(path).map_err(|_| unread())?;
    let mut bytes = Vec::new();
    f.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| unread())?;
    if bytes.len() as u64 > max {
        return Err(evidence_refused(
            ErrorCode::PolicyDenied,
            format!("{} is larger than {max} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

/// Standard base64 with padding (RFC 4648 §4).
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ABC[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_base64_is_the_standard_alphabet_with_padding() {
        for (raw, want) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff, 0xfe][..], "+//+"),
        ] {
            assert_eq!(base64(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn evidence_paths_are_plain_parts_only() {
        let sha = "a".repeat(40);
        assert_eq!(
            run_dir("G1-S1", &sha, &format!("evidence/G1-S1/{sha}/alpha.check@scene=intro")).as_deref(),
            Some("alpha.check@scene=intro")
        );
        for bad in [
            format!("evidence/G1-S2/{sha}/alpha.check"),
            format!("evidence/G1-S1/{sha}/../x"),
            format!("evidence/G1-S1/{sha}/a/b"),
            format!("evidence/G1-S1/{}/alpha.check", "a".repeat(8)),
            format!("other/G1-S1/{sha}/alpha.check"),
            String::new(),
        ] {
            assert_eq!(run_dir("G1-S1", &sha, &bad), None, "{bad}");
        }
        for ok in ["shot.png", "frame 01.png", "ação.txt", ".hidden"] {
            assert!(file_part_ok(ok), "{ok}");
        }
        for bad in [
            "", ".", "..", "a:b", "a\\b", "a/b", "x.", "x ", "CON", "nul.txt", "NUL .txt", "com1", "LPT9.log",
            "a\u{1b}b", "a*",
        ] {
            assert!(!file_part_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn brief_proof_lines_are_read_from_the_acceptance_block_only() {
        let text = "# S1: t\n\n## Acceptance\nproof: a.outside\n```acceptance\nrun: test -f x\nproof: a.one\nproof: \
                    a.two scene=lobby\nproof: a.bad scene\n```\n```text\nproof: a.other\n```\n";
        let lines = brief_lines(text);
        let got: Vec<(&str, Vec<(&str, &str)>)> = lines
            .iter()
            .map(|l| {
                (
                    l.item.as_str(),
                    l.values.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("a.one", vec![]),
                ("a.two", vec![("scene", "lobby")]),
                ("a.bad scene", vec![]),
            ]
        );
    }
}
