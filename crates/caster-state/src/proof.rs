//! The proof step's view of a project (docs/design/specialists.md §7.3): the receipts that count, and the built
//! slices whose proof is due. `next` ranks a `proof` action from it, and the engine builds the step's job from the
//! same view, so the two never select differently.
//!
//! - **Inputs, all at the integration head.** The exams that parse there (`specialists/<id>/proof/exam.toml`, by
//!   directory), the config committed there, every path of the slice's diff (`caster_io::gitx::Git::slice_paths`:
//!   both sides of a rename, the merge's own reading), the plan entry's class and the brief's `proof:` lines, as
//!   committed on the integration branch. A project with no exam at its integration head reads nothing more and has
//!   no proof step.
//! - **Due.** A slice built or reviewed (not merged, rejected or cut) whose lane head has no receipt for the pair
//!   (lane head, integration head), and whose selection ([`caster_core::proof::select`]) is not empty. A fix commit
//!   moves the lane head, and a merge into the integration branch moves the integration head: either makes the
//!   proof due again.
//! - **Receipts.** A `proof.ran` line counts only when its `step` names a done proof step record of the same slice
//!   that measured the same lane head and integration head and holds the line's digest ([`Receipts::index`],
//!   [`receipt_digest`]): lane code can append a line to the ledger (§7.9), not write the engine's step records
//!   through any op, so a line it appends under a real step's name with other content does not count.
//! - **Fails closed.** A slice whose selection cannot be read (git fails) is due with the reason ([`Due::error`]): its
//!   proof step fails with it, and its review and merge wait. Nothing at the merge refuses a slice for want of a
//!   receipt yet (`PROOF_MISSING`, SP14.a): `next` and the engine are the only gate.

use crate::Evidence;
use crate::paths::{git_env, integration_dir};
use crate::{SliceState, derive::sha7};
use caster_contracts::config::{ProjectConfig, ProofSection};
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::flow::AcceptanceKind;
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::proof::{Exam, Receipt};
use caster_contracts::state::{Flag, Stage};
use caster_core::config::{Project, is_specialist_id};
use caster_formats::exam::{EXAM_MAX_BYTES, exam_path};
use caster_io::gitx::Git;
use caster_op::Ctx;
use std::collections::BTreeMap;

pub use caster_core::proof::{ProofLine, Reason, RefusedLine, SelectedRun, Selection, meets, select, threshold_value};

/// The directory of every specialist at the root of a project.
const SPECIALISTS: &str = "specialists";

/// The digest a proof step record keeps of the receipt it recorded (`StepProof::receipt`): the SHA-256 of the
/// receipt's JSON as the ledger holds it, so the engine's line and a reader's parse of it give the same digest.
pub fn receipt_digest(r: &Receipt) -> String {
    caster_io::fsx::sha256_hex(&serde_json::to_vec(r).unwrap_or_default())
}

/// The receipts that count ([`Receipts::index`]), by slice and lane head, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Receipts(BTreeMap<(String, String), Vec<Receipt>>);

impl Receipts {
    /// Indexes the `proof.ran` lines of `ledger` that count: each whose `step` names a done proof step of `steps`
    /// with the same slice, lane head and integration head, whose record holds the line's [`receipt_digest`]. Read
    /// once per evidence read.
    pub fn index(ledger: &[LedgerLine], steps: &[StepRecord]) -> Self {
        let done: BTreeMap<&str, &StepRecord> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Proof && s.state == StepState::Done)
            .map(|s| (s.step.as_str(), s))
            .collect();
        let mut out: BTreeMap<(String, String), Vec<Receipt>> = BTreeMap::new();
        for line in ledger {
            let Event::ProofRan(r) = &line.event else {
                continue;
            };
            let backed = done.get(r.step.as_str()).is_some_and(|s| {
                s.slice.as_deref() == Some(r.id.as_str())
                    && s.proof.as_ref().is_some_and(|p| {
                        p.lane_head == r.lane_head
                            && p.integration == r.integration
                            && !p.receipt.is_empty()
                            && p.receipt == receipt_digest(r)
                    })
            });
            if backed && !r.lane_head.is_empty() {
                out.entry((r.id.clone(), r.lane_head.clone()))
                    .or_default()
                    .push(r.clone());
            }
        }
        Self(out)
    }

    /// The newest receipt of `slice` at `lane_head` measured on `integration`.
    pub fn for_pair(&self, slice: &str, lane_head: &str, integration: &str) -> Option<&Receipt> {
        self.0
            .get(&(slice.to_string(), lane_head.to_string()))
            .and_then(|v| v.iter().rev().find(|r| r.integration == integration))
    }

    /// The newest receipt of `slice` at `lane_head`, on any integration head.
    pub fn latest(&self, slice: &str, lane_head: &str) -> Option<&Receipt> {
        self.0
            .get(&(slice.to_string(), lane_head.to_string()))
            .and_then(|v| v.last())
    }
}

/// A slice whose proof step is due.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Due {
    /// The lane head to measure, a full SHA.
    pub lane_head: String,
    /// What runs ([`select`]): never empty, unless [`Due::error`] says why it could not be read.
    pub selection: Selection,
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
        Some(format!(
            "lane at {} on {}: {n} proof {runs}, no receipt",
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
    let mut out = BTreeMap::new();
    for dir in git.children(rev, SPECIALISTS)? {
        let Some(id) = dir.path.strip_prefix("specialists/").filter(|id| is_specialist_id(id)) else {
            continue;
        };
        if dir.mode != "040000" {
            continue;
        }
        let path = exam_path(id);
        let usable = git
            .children(rev, &format!("{SPECIALISTS}/{id}/proof"))?
            .into_iter()
            .any(|e| {
                e.path == path
                    && matches!(e.mode.as_str(), "100644" | "100755")
                    && e.size.is_some_and(|n| n <= EXAM_MAX_BYTES)
            });
        if usable
            && let Some(text) = git.show_file(rev, &path)?
            && let Ok(exam) = caster_formats::exam::parse(&text)
        {
            out.insert(id.to_string(), exam);
        }
    }
    Ok(out)
}

/// The `proof:` lines of a brief's acceptance block (`caster_formats::brief::parse`, `AcceptanceKind::Proof`), each
/// read with `caster_formats::brief::proof_line`, the brief lint's own reading (BR010). A line that does not read so
/// is kept whole as its item, so the selection refuses it and the engine records it `missing`, never drops it. A
/// brief that does not parse has no lines.
pub fn brief_lines(text: &str) -> Vec<ProofLine> {
    let Ok(brief) = caster_formats::brief::parse(text) else {
        return Vec::new();
    };
    caster_formats::brief::acceptance(&brief)
        .iter()
        .filter(|c| c.kind == AcceptanceKind::Proof)
        .map(|c| match caster_formats::brief::proof_line(&c.text) {
            Ok(l) => ProofLine {
                item: l.item,
                values: l.values,
            },
            Err(_) => ProofLine {
                item: c.text.trim().to_string(),
                values: BTreeMap::new(),
            },
        })
        .collect()
}

/// The slice's selection at the pair ([`select`]): the integration head's exams and config, the diff's paths, the
/// plan entry's class and the brief's `proof:` lines as committed at `integration`.
pub fn selection_of(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    integration: &str,
    lane_head: &str,
    slice: &SliceState,
) -> Result<Selection, caster_contracts::CasterError> {
    let paths = git.slice_paths(integration, lane_head)?;
    let class = slice.facts.planned.as_ref().map_or("", |p| p.class.as_str());
    let brief = format!("{}/{}.md", cfg.paths.briefs.trim_end_matches('/'), slice.id.raw);
    let lines = git
        .show_file(integration, &brief)?
        .map(|t| brief_lines(&t))
        .unwrap_or_default();
    Ok(select(cfg, exams, &paths, class, &lines))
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
/// the reason ([`Due::error`]), never not due.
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
    let exams = match exams_at(&git, &head) {
        Ok(x) if x.is_empty() => return v,
        Ok(x) => Ok(x),
        Err(e) => Err(format!("{}: {}", e.code.as_str(), e.message)),
    };
    let env = git_env(&ctx.env);
    let cfg = Project::load_from_git_with(&p.main_root, &head, &|c| env.apply(c))
        .map(|p| p.cfg)
        .unwrap_or_else(|_| p.config.clone());
    for s in slices.iter().filter(|s| candidate(s)) {
        let lane = s.facts.lane_head.clone().unwrap_or_default();
        if receipts.for_pair(&s.id.raw, &lane, &head).is_some() {
            continue;
        }
        let read = match &exams {
            Ok(x) => {
                selection_of(&git, &cfg, x, &head, &lane, s).map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
            }
            Err(e) => Err(e.clone()),
        };
        let due = match read {
            Ok(selection) if selection.is_empty() => continue,
            Ok(selection) => Due {
                lane_head: lane,
                selection,
                error: String::new(),
            },
            Err(error) => Due {
                lane_head: lane,
                selection: Selection::default(),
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

#[cfg(test)]
mod tests {
    use super::*;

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
