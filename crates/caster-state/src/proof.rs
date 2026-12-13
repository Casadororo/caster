//! The proof step's view of a project (docs/design/specialists.md §7.3): the receipts that count, and the built
//! slices whose proof is due. `next` ranks a `proof` action from it, and the engine builds the step's job from the
//! same view, so the two never select differently.
//!
//! - **Inputs, all at the integration head.** The exams that parse there (`specialists/<id>/proof/exam.toml`, by
//!   directory), the config committed there, every path of the slice's diff (`caster_io::gitx::Git::slice_paths`:
//!   both sides of a rename, the merge's own reading), the plan entry's class and `rebaseline` items, and the
//!   brief's `proof:` lines, as committed on the integration branch; and from the ledger whether the slice is a
//!   specialist's own preparation (`caster_core::proof::preparing`: its unarmed items end `not_armed` and count
//!   toward nothing, specialists §6.2). A project with no exam at its integration head reads nothing more and has no
//!   proof step.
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
//! - **The machine (§8, SP18.e).** A due proof whose items take `@machine/display` or `@machine/quiet` runs by day
//!   only once the owner's `machine` act lets it, else in the night window ([`ProofView::machine_free`]): the act
//!   lets go the jobs the engine had queued when it was recorded ([`machine_queue`]), never one queued later.
//! - **The reads (§9.3).** `caster proof show` lists the same receipts that count, and `caster evidence file` reads
//!   one evidence file only through a counted receipt's run and its manifest, refusing any link or reparse point on
//!   the way. Both are withheld from reviewers by op name (`caster_hooks::REVIEWER_WITHHELD`, R-REV-01): a review
//!   reads the engine's staged copy, never the ops dir.

use crate::Evidence;
use crate::paths::{git_env, integration_dir};
use crate::{SliceState, derive::sha7};
use caster_contracts::config::{ProjectConfig, ProofSection};
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::proof::{EvidenceManifest, Exam, ItemResult, Receipt, ReceiptLabel};
use caster_contracts::state::{
    EvidenceFileOutput, Flag, ProofShow, ProofShowGolden, ProofShowItem, ProofShowReceipt, RemeasureCapture, Stage,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, is_specialist_id};
use caster_formats::exam::{EXAM_MAX_BYTES, exam_path};
use caster_io::gitx::Git;
use caster_op::Ctx;
use std::collections::BTreeMap;

pub use caster_core::proof::{
    INSTRUMENT_EXTENSIONS, ProofLine, REMEASURE, Reason, RefusedLine, Remeasure, RemeasureFloor, SelectedRun,
    Selection, Unusable, armed, env_changed, env_changed_item, is_regression, kill_table_dir, meets, no_worse,
    preparing, regression_runs, remeasure_runs, run_text, select, select_nightly, threshold_value, threshold_words,
};

/// The directory of every specialist at the root of a project.
const SPECIALISTS: &str = "specialists";

/// The receipts that count and the digest a proof step record keeps of its receipt: one reading for `next`, the
/// engine and the merge (`caster_io::receipts`).
pub use caster_io::receipts::{
    Blocked, KillTables, Receipts, Standing, blocked, fingerprint_digest, kill_table_digest, receipt_digest,
};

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
    /// The night job (specialists §8, [`Night`]): its window, whether it is due, what it runs, and the card of a
    /// failure.
    pub night: Night,
    /// What lets a proof that takes a machine lease run by day (specialists §8, [`Machine`]): the engine's queue and
    /// the owner's newest `machine` act.
    pub machine: Machine,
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

    /// The `why` of the night job's proof action, while it is due ([`Night::due`]): the integration head, the runs and
    /// the window's opening, so a new head or a new night is a new action whose attempts count afresh.
    pub fn night_why(&self) -> Option<String> {
        let n = &self.night;
        let opened = n.opened.filter(|_| n.due)?;
        let runs = n.selection.runs.len();
        let last = match &n.last {
            Some(r) => format!("the last one measured {}", sha7(&r.integration)),
            None => "none recorded yet".to_string(),
        };
        Some(format!(
            "the night job: {runs} quiet {} at {} in the night window {} opened {}; {last}",
            if runs == 1 { "run" } else { "runs" },
            sha7(&self.integration),
            n.window,
            opened.format("%Y-%m-%d %H:%M")
        ))
    }
}

// ───────────────────────────── the machine act (specialists §8)

/// What the `machine` act reads (specialists §8): the jobs the engine queued for the machine, as `state.json` holds
/// them, and when the owner's newest act was recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Machine {
    /// When the newest `machine` act with provenance was recorded ([`machine_at`]).
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    /// The engine's queue ([`machine_queue`]), from `state.json`; empty while the engine never ran.
    pub queue: Vec<caster_contracts::engine::MachineWait>,
}

/// Whether a lease is one the machine act lets go: `@machine/display` or `@machine/quiet`.
pub fn machine_lease(token: &str) -> bool {
    token == crate::MACHINE_DISPLAY || token == crate::MACHINE_QUIET
}

/// When the newest `machine` act with provenance was recorded in `ledger`: the owner's typed prompt, terminal or app
/// (R-OWN-02); a line without provenance lets nothing go.
pub fn machine_at(ledger: &[LedgerLine]) -> Option<chrono::DateTime<chrono::Utc>> {
    ledger
        .iter()
        .filter(|l| {
            matches!(&l.event, Event::OwnerAct(a)
                if a.act == caster_contracts::ledger::ActKind::Machine && a.provenance.is_some())
        })
        .map(|l| l.ts)
        .max()
}

/// The engine's machine queue after a view (specialists §8): one entry per due proof whose items take a machine
/// lease (`leases.proofs`), at the pair it is due at (its lane head, the view's integration head), in slice order.
/// An entry of `old` for the same slice and pair keeps its time; any other is queued at `now`. A proof no longer
/// due, or due at another pair, leaves the queue: its next pair is a new job, which no earlier act lets go. So does
/// the proof of a slice `stopped` names (its specialist starts nothing, R-SPEC-05): the owner's card does not show it,
/// so no act may let it go, and it is queued afresh once its specialist starts work again.
pub fn machine_queue(
    view: &ProofView,
    leases: &crate::Leases,
    stopped: impl Fn(&str) -> bool,
    old: &[caster_contracts::engine::MachineWait],
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<caster_contracts::engine::MachineWait> {
    leases
        .proofs
        .iter()
        .filter(|(id, takes)| takes.iter().any(|t| machine_lease(t)) && !stopped(id))
        .filter_map(|(id, _)| {
            let due = view.due.get(id).filter(|d| d.error.is_empty())?;
            let same = |w: &&caster_contracts::engine::MachineWait| {
                w.slice == *id && w.lane_head == due.lane_head && w.integration == view.integration
            };
            Some(old.iter().find(same).cloned().unwrap_or_else(|| {
                let mut w = caster_contracts::engine::MachineWait::default();
                w.slice = id.clone();
                w.lane_head = due.lane_head.clone();
                w.integration = view.integration.clone();
                w.since = Some(now);
                w
            }))
        })
        .collect()
}

impl ProofView {
    /// Whether the due proof of `slice` may take the machine now (specialists §8): the night window is open, or the
    /// engine queued it at the pair it is due at and the owner's newest `machine` act was recorded at or after that.
    /// A proof the engine has not queued yet, or queued at another pair, waits: an act lets go only what was queued
    /// when it was recorded.
    pub fn machine_free(&self, slice: &str) -> bool {
        if self.night.opened.is_some() {
            return true;
        }
        let (Some(due), Some(at)) = (self.due.get(slice), self.machine.at) else {
            return false;
        };
        self.machine.queue.iter().any(|w| {
            w.slice == slice
                && w.lane_head == due.lane_head
                && w.integration == self.integration
                && w.since.is_some_and(|since| since <= at)
        })
    }

    /// The night window as written at the integration head, when it reads; `None` when `[proof] night` sets none.
    pub fn night_window(&self) -> Option<&str> {
        NightWindow::parse(&self.night.window)
            .ok()
            .flatten()
            .map(|_| self.night.window.as_str())
    }

    /// What a due proof that takes the machine leases `takes` waits for by day: "the owner's `caster machine` or the
    /// night window 22:00-06:00 (its items take `@machine/display`)".
    pub fn machine_wait(&self, takes: &std::collections::BTreeSet<String>) -> String {
        let leases: Vec<String> = takes.iter().map(|t| format!("`{t}`")).collect();
        let window = match self.night_window() {
            Some(w) => format!(" or the night window {w}"),
            None => String::new(),
        };
        let none = if window.is_empty() {
            "; `[proof] night` sets no window"
        } else {
            ""
        };
        format!(
            "the owner's `caster machine`{window} (its items take {}{none})",
            leases.join(" and ")
        )
    }
}

/// The slice part of a debt job's step, its machine queue entry and its evidence (`debt@<specialist>`, specialists
/// §6.2): no slice ID holds `@`, so it names no slice's lane or evidence.
pub const DEBT_PREFIX: &str = "debt@";

/// The slice part of the job that measures `specialist`'s debt ([`DEBT_PREFIX`]).
pub fn debt_slice(specialist: &str) -> String {
    format!("{DEBT_PREFIX}{specialist}")
}

/// The specialist a debt job's slice part names, when `slice` is one ([`debt_slice`]).
pub fn debt_of(slice: &str) -> Option<&str> {
    slice.strip_prefix(DEBT_PREFIX).filter(|s| !s.is_empty())
}

// ───────────────────────────── the night job (specialists §8)

/// The `id` of a night receipt (`proof.ran`) and the directory of its evidence (`@ops/evidence/nightly/<head>/`): no
/// slice's. A night receipt counts only with its done proof step that has no slice ([`night_runs`]), and a slice's
/// receipts only with a step of that slice (`Receipts::index`), so neither reader ever counts the other's.
pub const NIGHTLY: &str = "nightly";

/// `[proof] night`: a window of the owner's local wall-clock time, `HH:MM-HH:MM`, across midnight when its end is not
/// after its start. Read in wall-clock time, a daylight-saving change moves it with the clock: a window opens at the
/// first local time at or after its start (a start the clock skips opens at the jump), and the hour a clock repeats
/// stays in the same window ([`NightWindow::opened`] gives both passes the same opening).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NightWindow {
    pub start: chrono::NaiveTime,
    pub end: chrono::NaiveTime,
}

impl NightWindow {
    /// Reads `[proof] night`: `None` for `""` (no night); `HH:MM-HH:MM` with two different times, two digits each,
    /// else why not.
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let bad = || format!("[proof] night = {text:?} does not read: write HH:MM-HH:MM in local time, or \"\"");
        let time = |t: &str| {
            let t = t.trim();
            let shaped = t.len() == 5 && t.as_bytes()[2] == b':' && t.bytes().filter(u8::is_ascii_digit).count() == 4;
            shaped
                .then(|| chrono::NaiveTime::parse_from_str(t, "%H:%M").ok())
                .flatten()
        };
        let (a, b) = text.split_once('-').ok_or_else(bad)?;
        let (Some(start), Some(end)) = (time(a), time(b)) else {
            return Err(bad());
        };
        if start == end {
            return Err(format!(
                "[proof] night = {text:?} is an empty window: its start and end are the same"
            ));
        }
        Ok(Some(Self { start, end }))
    }

    /// When the window that holds the local time `local` opened, as a local time: the start on `local`'s date, or on
    /// the day before for the part of a window across midnight after it; `None` outside the window.
    pub fn opened(&self, local: chrono::NaiveDateTime) -> Option<chrono::NaiveDateTime> {
        let t = local.time();
        let day = local.date();
        if self.start < self.end {
            (self.start <= t && t < self.end).then(|| day.and_time(self.start))
        } else if t >= self.start {
            Some(day.and_time(self.start))
        } else if t < self.end {
            day.pred_opt().map(|d| d.and_time(self.start))
        } else {
            None
        }
    }
}

/// The local wall-clock time of `at` on this machine: the night window's clock (the owner's).
pub fn local_time(at: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDateTime {
    at.with_timezone(&chrono::Local).naive_local()
}

/// One night receipt that counts, with when its proof step started.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct NightRun {
    pub receipt: caster_contracts::proof::Receipt,
    pub started: Option<chrono::DateTime<chrono::Utc>>,
}

/// The night receipts that count, oldest first: each `proof.ran` line whose `id` is [`NIGHTLY`] and whose `step`
/// names a done proof step record with no slice that measured the line's integration head (its lane head, its
/// integration head and its subject the same commit) and holds the line's digest. Lane code can append a line (§7.9):
/// one under a real step's name with other content counts for nothing, as a slice's receipt.
pub fn night_runs(ledger: &[LedgerLine], steps: &[caster_contracts::engine::StepRecord]) -> Vec<NightRun> {
    use caster_contracts::engine::{StepKind, StepState};
    let done: BTreeMap<&str, &caster_contracts::engine::StepRecord> = steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && s.state == StepState::Done && s.slice.is_none())
        .map(|s| (s.step.as_str(), s))
        .collect();
    ledger
        .iter()
        .filter_map(|line| {
            let Event::ProofRan(r) = &line.event else {
                return None;
            };
            let s = done.get(r.step.as_str()).filter(|_| r.id == NIGHTLY)?;
            let p = s.proof.as_ref()?;
            let backed = !r.integration.is_empty()
                && r.lane_head == r.integration
                && r.subject == r.integration
                && p.integration == r.integration
                && p.lane_head == r.lane_head
                && !p.receipt.is_empty()
                && p.receipt == receipt_digest(r);
            backed.then(|| NightRun {
                receipt: r.clone(),
                started: s.started_at,
            })
        })
        .collect()
}

/// Whether a step is the night job, under way.
pub(crate) fn night_under_way(s: &caster_contracts::engine::StepRecord) -> bool {
    s.kind == caster_contracts::engine::StepKind::Proof && s.slice.is_none() && crate::next::under_way(s)
}

/// The night job as `next` and the engine read it (specialists §8).
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Night {
    /// `[proof] night` as committed at the integration head, trimmed.
    pub window: String,
    /// Why it does not read, else empty: no night job runs.
    pub problem: String,
    /// When the window open now opened, in local wall-clock time; `None` outside it, or with no window.
    pub opened: Option<chrono::NaiveDateTime>,
    /// What the job runs at the integration head ([`select_nightly`] over the usable exams there): read only while
    /// the window is open, or while it does not read.
    pub selection: Selection,
    /// The job is due: the window is open, an exam at the integration head names a quiet item, the newest night
    /// receipt that counts measured another integration head (or there is none), and no night receipt counts from a
    /// step started since the window opened (one run a night; a step that failed with no receipt is tried again).
    pub due: bool,
    /// The newest night receipt that counts.
    pub last: Option<caster_contracts::proof::Receipt>,
    /// The newest night receipt failed: the owner's card ([`NightFailure`]).
    pub failed: Option<NightFailure>,
}

/// The card of a failed night receipt: what failed where, and the merges since the last pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NightFailure {
    /// The integration head the failing receipt measured, a full SHA.
    pub head: String,
    /// Each run that did not pass: `<item>[ <key>=<value>]: <result>`.
    pub failing: Vec<String>,
    /// The integration head of the newest night receipt that passed; `None` when none did.
    pub passed_at: Option<String>,
    /// The slices merged since (their `merged` commits in `<passed_at>..<head>`, or since the first night receipt's
    /// head when none passed), in ledger order: only the `merged` lines whose `id` is a slice ID of the project's
    /// grammar, so a line lane code appended names no free text in the owner's request.
    pub merges: Vec<String>,
    /// The other commits in that range.
    pub others: usize,
    /// Why the range cannot be read, else empty.
    pub error: String,
}

/// Whether `[proof] night` reads and its window holds `local`.
fn night_open(window: &str, local: chrono::NaiveDateTime) -> bool {
    NightWindow::parse(window)
        .ok()
        .flatten()
        .is_some_and(|w| w.opened(local).is_some())
}

/// Whether the night job is due (pure, [`Night::due`]): the window opened at `opened`, the integration head `head`,
/// and the night receipts that count, oldest first, each with its step's local start.
pub fn night_due(
    opened: Option<chrono::NaiveDateTime>,
    head: &str,
    runs: &[(String, Option<chrono::NaiveDateTime>)],
) -> bool {
    let Some(opened) = opened else {
        return false;
    };
    let moved = runs.last().is_none_or(|(at, _)| at != head);
    let ran_tonight = runs.iter().any(|(_, started)| started.is_some_and(|s| s >= opened));
    moved && !ran_tonight
}

/// The night part of the view ([`Night`]), at the integration head `v.integration` with `v`'s `[proof]`, exams and
/// unusable exams, read at the local time `local`; `ids` reads the slice IDs of the failure card's merges.
fn night(
    git: &Git,
    e: &Evidence,
    v: &ProofView,
    runs: &[NightRun],
    local: chrono::NaiveDateTime,
    ids: &caster_core::ids::IdGrammar,
) -> Night {
    let mut n = Night {
        window: v.proof.night.trim().to_string(),
        ..Night::default()
    };
    let window = NightWindow::parse(&n.window).unwrap_or_else(|why| {
        n.problem = why;
        None
    });
    n.opened = window.and_then(|w| w.opened(local));
    // Read while the window is open, and while it does not read (its card names the quiet items it keeps idle).
    if n.opened.is_some() || !n.problem.is_empty() {
        // An exam that cannot be used runs no item at night either.
        let usable: BTreeMap<String, Exam> = v
            .exams
            .iter()
            .filter(|(id, _)| !v.invalid.contains_key(*id))
            .map(|(id, x)| (id.clone(), x.clone()))
            .collect();
        n.selection = select_nightly(&usable);
    }
    let times: Vec<(String, Option<chrono::NaiveDateTime>)> = runs
        .iter()
        .map(|r| (r.receipt.integration.clone(), r.started.map(local_time)))
        .collect();
    n.due = !n.selection.is_empty() && night_due(n.opened, &v.integration, &times);
    n.last = runs.last().map(|r| r.receipt.clone());
    if let Some(r) = runs.last().filter(|r| r.receipt.label == ReceiptLabel::Failed) {
        n.failed = Some(night_failure(git, e, runs, &r.receipt, ids));
    }
    n
}

/// The card of the failing night receipt `failed` ([`NightFailure`]).
fn night_failure(
    git: &Git,
    e: &Evidence,
    runs: &[NightRun],
    failed: &Receipt,
    ids: &caster_core::ids::IdGrammar,
) -> NightFailure {
    let mut f = NightFailure {
        head: failed.integration.clone(),
        failing: failed
            .items
            .iter()
            .filter(|i| i.result != ItemResult::Pass)
            .map(|i| {
                let args: String = i.args.iter().map(|(k, v)| format!(" {k}={v}")).collect();
                format!("{}{args}: {}", i.item, i.result.as_str())
            })
            .collect(),
        passed_at: runs
            .iter()
            .rev()
            .find(|r| r.receipt.label == ReceiptLabel::Passed)
            .map(|r| r.receipt.integration.clone()),
        ..NightFailure::default()
    };
    // Since the last pass, else since the first night run: never the whole history, read on every view.
    let base = f
        .passed_at
        .clone()
        .or_else(|| runs.first().map(|r| r.receipt.integration.clone()))
        .unwrap_or_else(|| f.head.clone());
    if base == f.head {
        return f;
    }
    match git.log(&format!("{base}..{}", f.head), None, None) {
        Ok(commits) => {
            let shas: std::collections::BTreeSet<&str> = commits.iter().map(|c| c.sha.as_str()).collect();
            let mut merged: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
            for line in &e.ledger {
                if let Event::Merged(m) = &line.event
                    && ids.is_id(&m.id)
                    && shas.contains(m.sha.as_str())
                    && merged.insert(m.sha.as_str())
                    && !f.merges.contains(&m.id)
                {
                    f.merges.push(m.id.clone());
                }
            }
            f.others = shas.len().saturating_sub(merged.len());
        }
        Err(err) => f.error = format!("{}: {}", err.code.as_str(), err.message),
    }
    f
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
/// plan entry's class and `rebaseline` items, the brief's `proof:` lines as committed at `integration`, and whether
/// the slice is a specialist's own preparation (`caster_core::proof::preparing`, over the owner acts and
/// `charter.opened` records of `events`, the ledger).
pub fn selection_of(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    integration: &str,
    lane_head: &str,
    slice: &SliceState,
    events: &[LedgerLine],
) -> Result<Selection, caster_contracts::CasterError> {
    let paths = git.slice_paths(integration, lane_head)?;
    selection_over(git, cfg, exams, integration, &paths, slice, events)
}

/// [`selection_of`] over the slice's diff `paths`, read once by the caller.
fn selection_over(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    integration: &str,
    paths: &[String],
    slice: &SliceState,
    events: &[LedgerLine],
) -> Result<Selection, caster_contracts::CasterError> {
    let class = slice.facts.planned.as_ref().map_or("", |p| p.class.as_str());
    let rebaseline = slice
        .facts
        .planned
        .as_ref()
        .map_or(&[][..], |p| p.rebaseline.as_slice());
    let lines = brief_at(git, cfg, integration, slice)?;
    let preparing = caster_core::proof::preparing(cfg, &slice.id.raw, events);
    Ok(select(cfg, exams, paths, class, rebaseline, &lines, preparing))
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

/// The integration head's proof with no slice in it (docs/design/specialists.md §6.2): the head, its `[proof]`, its
/// usable exams and those that cannot be used, read as [`view`] reads them, with nothing due, and its night window
/// (`night.window`, and `night.opened` at the context's local time; nothing else of the night job). What the engine's
/// debt job reads, which needs no slice built. Empty when the integration branch or its exams cannot be read.
pub fn head_view(ctx: &Ctx) -> ProofView {
    let mut v = ProofView::default();
    let Ok(p) = ctx.project() else {
        return v;
    };
    let Ok(git) = Git::open_with(&integration_dir(p), git_env(&ctx.env)) else {
        return v;
    };
    let Ok(head) = git.rev_parse(&format!("refs/heads/{}", p.config.git.integration_branch)) else {
        return v;
    };
    let Ok(read) = exams_read_at(&git, &head) else {
        return v;
    };
    let env = git_env(&ctx.env);
    let Ok(cfg) = Project::load_from_git_with(&p.main_root, &head, &|c| env.apply(c)).map(|p| p.cfg) else {
        return v;
    };
    v.invalid = caster_core::proof::unusable(&read, &cfg);
    v.exams = read
        .into_iter()
        .filter_map(|(id, x)| x.ok().map(|exam| (id, exam)))
        .collect();
    v.integration = head;
    v.proof = cfg.proof.clone();
    v.night.window = cfg.proof.night.trim().to_string();
    v.night.opened = NightWindow::parse(&v.night.window)
        .ok()
        .flatten()
        .and_then(|w| w.opened(local_time(ctx.now())));
    v
}

/// The proof view of the project (module docs). No integration branch, or none that resolves, is no proof: nothing
/// merges without it either. Exams git cannot list, or a slice's selection git cannot read, make the slice due with
/// the reason ([`Due::error`]), never not due. A slice whose work an exam at the integration head that cannot be used
/// guards is held ([`ProofView::held`]), never due: its items cannot run, and the merge refuses it (`EXAM_INVALID`).
/// A slice that changes exam data with no kill table for its lane head is due for the table ([`Due::kill`]), even
/// when nothing is selected or no exam is at the integration head yet (a specialist's first exam). The night job
/// ([`Night`], specialists §8) is read too, in this machine's local time: the integration head is read when a slice
/// may need a proof, when the window is open by the working config, when a night job is under way, when the newest
/// night receipt failed (its card), or when the engine queued a debt job for the machine (`debt_queued`: the machine
/// card names its runs and the window).
pub(crate) fn view(
    ctx: &Ctx,
    e: &Evidence,
    slices: &[SliceState],
    receipts: &Receipts,
    debt_queued: bool,
) -> ProofView {
    let mut v = ProofView::default();
    let Ok(p) = ctx.project() else {
        return v;
    };
    let local = local_time(ctx.now());
    let runs = night_runs(&e.ledger, &e.steps);
    let night_wanted = night_open(&p.config.proof.night, local)
        || NightWindow::parse(&p.config.proof.night).is_err()
        || e.steps.iter().any(night_under_way)
        || runs.last().is_some_and(|r| r.receipt.label == ReceiptLabel::Failed);
    let candidates = slices.iter().any(candidate);
    if e.integration.head.is_empty() || !(candidates || night_wanted || debt_queued) {
        return v;
    }
    let Ok(git) = Git::open_with(&integration_dir(p), git_env(&ctx.env)) else {
        return v;
    };
    let Ok(head) = git.rev_parse(&format!("refs/heads/{}", p.config.git.integration_branch)) else {
        return v;
    };
    let ids = caster_core::ids::IdGrammar::from_cfg(&p.config.ids).unwrap_or_default();
    let read = match exams_read_at(&git, &head) {
        // No exam and no specialist: nothing selects, and no slice can bring exam data the merge would take; a night
        // receipt's card may still stand.
        Ok(x) if x.is_empty() && p.config.specialists.is_empty() => {
            if !runs.is_empty() {
                v.integration = head;
                v.night = night(&git, e, &v, &runs, local, &ids);
            }
            return v;
        }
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
                Ok(x) => selection_over(&git, &cfg, x, &head, &paths, s, &e.ledger)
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
    v.night = night(&git, e, &v, &runs, local, &ids);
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

/// The `<RUN>` of `evidence file` that names a receipt's goldens rather than a run: never an evidence directory's
/// name, which is an item's (`<specialist>.<name>`, with its dot) or `run-<n>`.
pub const GOLDEN_RUN: &str = "golden";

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
    (plain_part(id) && full_sha(subject) && plain_part(rest) && rest != GOLDEN_RUN).then(|| rest.to_string())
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

/// The item whose artifacts `item` analyzes (`from`) in the exam at `integration`, as [`threshold_at`] reads that
/// exam; empty for a producer, or when it does not read there.
fn from_at(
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
    item.split_once('.')
        .and_then(|(specialist, _)| at.get(specialist))
        .and_then(|x| x.items.get(item))
        .map(|d| d.from.trim().to_string())
        .unwrap_or_default()
}

/// The manifest of the run `run` of receipt `r` (its line `it`), under the ops dir `ops`: every part from
/// `@ops/evidence/` down to it a real directory or file ([`walk`]), parsing, and naming that receipt's slice, step,
/// commit, item and values.
fn manifest_of(
    ops: &std::path::Path,
    id: &str,
    r: &caster_contracts::proof::Receipt,
    it: &caster_contracts::proof::ReceiptItem,
    run: &str,
) -> Result<(std::path::PathBuf, EvidenceManifest), CasterError> {
    let short = r.subject.get(..8).unwrap_or(&r.subject);
    let denied = |why: String| evidence_refused(ErrorCode::PolicyDenied, why);
    let bundle = walk(&ops.join(EVIDENCE_DIR), &format!("{id}/{}/{run}", r.subject), false)?;
    let manifest_path = walk(&bundle, MANIFEST_FILE, true)?;
    let text = read_capped(&manifest_path, MANIFEST_MAX_BYTES)?;
    let m: EvidenceManifest = serde_json::from_slice(&text)
        .map_err(|_| denied(format!("the manifest of run {run} at {short} does not parse")))?;
    if m.id != id || m.subject != r.subject || m.step != r.step || m.item != it.item || m.args != it.args {
        return Err(denied(format!(
            "the manifest of run {run} at {short} is not the one step {} wrote for it",
            r.step
        )));
    }
    Ok((bundle, m))
}

/// What [`goldens_at`] read, by integration head: each specialist's rubric goldens, and each item's golden directory.
#[derive(Default)]
struct GoldenCache {
    rubrics: BTreeMap<(String, String), Vec<ProofShowGolden>>,
    dirs: BTreeMap<(String, String), Vec<ProofShowGolden>>,
}

/// The most files [`baseline_goldens`] lists of one item's golden directory, and the deepest it looks.
const BASELINE_FILES_MAX: usize = 4096;
const BASELINE_DEPTH_MAX: usize = 16;

/// The goldens the rubrics name at `integration` for each specialist with a run among `items` (specialists §7.4): the
/// set the engine stages for the reviewer (`specialists/<id>/proof/rubric.toml`, a regular file of at most
/// `RUBRIC_MAX_BYTES`, each `[[item]]`'s `golden` under `proof/`), each with the rubric item that names it and its
/// question. A rubric that is not there or does not read gives none. Then, for each item a run among `items` ran in
/// report mode (§6.5), the files of its current golden directory there ([`baseline_goldens`]): what the owner's
/// accept replaces with the run's candidate. `cache` keeps each (integration head, specialist or item)'s.
fn goldens_at(
    git: Option<&Git>,
    cache: &mut GoldenCache,
    integration: &str,
    items: &[caster_contracts::proof::ReceiptItem],
) -> Vec<ProofShowGolden> {
    let Some(git) = git.filter(|_| full_sha(integration)) else {
        return Vec::new();
    };
    let specialists: std::collections::BTreeSet<&str> = items
        .iter()
        .filter_map(|it| it.item.split_once('.').map(|(s, _)| s))
        .filter(|s| is_specialist_id(s))
        .collect();
    let mut out = Vec::new();
    for s in specialists {
        let listed = cache
            .rubrics
            .entry((integration.to_string(), s.to_string()))
            .or_insert_with(|| rubric_goldens(git, integration, s));
        out.extend(listed.iter().cloned());
    }
    let reported: std::collections::BTreeSet<&str> =
        items.iter().filter(|it| it.report).map(|it| it.item.trim()).collect();
    for item in reported {
        let listed = cache
            .dirs
            .entry((integration.to_string(), item.to_string()))
            .or_insert_with(|| baseline_goldens(git, integration, item));
        out.extend(listed.iter().cloned());
    }
    out
}

/// The files of item `item`'s current golden at `integration` (specialists §6.5): every regular file under
/// `specialists/<id>/proof/golden/<item>/` there, sorted, at most [`BASELINE_FILES_MAX`] and [`BASELINE_DEPTH_MAX`]
/// directories down, each marked `baseline` with the item. None when the item's name is no plain directory name, the
/// directory is not there, or git does not read; a link or a submodule there is not listed.
fn baseline_goldens(git: &Git, integration: &str, item: &str) -> Vec<ProofShowGolden> {
    let Some((s, _)) = item.split_once('.') else {
        return Vec::new();
    };
    if !is_specialist_id(s) || item.contains('/') || !caster_formats::rubric::golden_ok(item) {
        return Vec::new();
    }
    golden_tree(git, integration, &format!("{SPECIALISTS}/{s}/proof/golden/{item}"))
        .0
        .into_iter()
        .map(|path| {
            let mut g = ProofShowGolden::default();
            g.item = item.to_string();
            g.path = path;
            g.baseline = true;
            g
        })
        .collect()
}

/// The regular files under the directory `dir` of `rev`'s tree, sorted, at most [`BASELINE_FILES_MAX`] and
/// [`BASELINE_DEPTH_MAX`] directories down, and whether anything else is there (a link, a submodule, a directory too
/// deep, more files than that): what [`baseline_goldens`] lists and a re-measure captures ([`remeasure_captures`]).
fn golden_tree(git: &Git, rev: &str, dir: &str) -> (Vec<String>, bool) {
    let mut files: Vec<String> = Vec::new();
    let mut odd = false;
    let mut dirs: Vec<(String, usize)> = vec![(dir.to_string(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = git.children(rev, &dir) else {
            odd = true;
            continue;
        };
        for e in entries {
            match e.mode.as_str() {
                "100644" | "100755" => files.push(e.path),
                "040000" if depth < BASELINE_DEPTH_MAX => dirs.push((e.path, depth + 1)),
                _ => odd = true,
            }
        }
        // Well past any golden a run's evidence (`[proof] evidence_cap_mb`) makes: stop reading git there.
        if files.len() > BASELINE_FILES_MAX * 4 {
            odd = true;
            break;
        }
    }
    files.sort();
    if files.len() > BASELINE_FILES_MAX {
        files.truncate(BASELINE_FILES_MAX);
        odd = true;
    }
    (files, odd)
}

/// The specialists the environment's re-measure of receipt `r` re-measured (specialists §6.5, SP19.e) and the
/// fingerprint each one's goldens' record held, read at the integration head it ran on as the engine chose them when
/// it planned the job: each specialist `cfg` configures with a usable exam among `exams` (the exams there) holding a
/// baseline item, whose `env.toml` there is a file that parses and records another fingerprint than `r`'s. By
/// specialist.
pub(crate) fn remeasured_specialists(
    git: &Git,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    r: &Receipt,
) -> BTreeMap<String, caster_contracts::proof::Fingerprint> {
    let digest = fingerprint_digest(&r.fingerprint);
    let mut out = BTreeMap::new();
    for (id, exam) in exams {
        let baseline = exam
            .items
            .values()
            .any(|i| i.tier == Some(caster_contracts::proof::ExamTier::Baseline));
        if !baseline || !cfg.specialists.contains_key(id) {
            continue;
        }
        let read = git
            .show_file(&r.integration, &caster_formats::exam::env_path(id))
            .ok()
            .flatten()
            .and_then(|t| caster_formats::exam::parse_env(&t).ok());
        if let Some(env) = read
            && fingerprint_digest(&env.fingerprint) != digest
        {
            out.insert(id.clone(), env.fingerprint);
        }
    }
    out
}

/// The golden directories the environment's re-measure of receipt `r` captures again for `specialists`, with `exams`
/// the exams at its integration head (specialists §6.5): the runs the engine planned from each one's exam and the
/// golden directories there (`caster_core::proof::remeasure_runs`; a directory holding anything but regular files is
/// not captured), each with the run whose artifacts replace its files. One whose run is not in `r` or did not pass,
/// whose manifest under the ops dir `ops` does not read ([`manifest_of`]) or names no file, or that lacks a file the
/// golden holds is kept as it is, and says why, as the engine's accept keeps it (the engine also checks each file's
/// bytes against the manifest, which this read does not).
pub(crate) fn remeasure_captures(
    git: &Git,
    ops: &std::path::Path,
    exams: &BTreeMap<String, Exam>,
    r: &Receipt,
    specialists: &[String],
) -> Vec<RemeasureCapture> {
    let mut out = Vec::new();
    for sp in specialists {
        let Some(exam) = exams.get(sp) else {
            continue;
        };
        let root = format!("{SPECIALISTS}/{sp}/proof/golden");
        let Ok(entries) = git.children(&r.integration, &root) else {
            continue;
        };
        let names: Vec<String> = entries
            .iter()
            .filter(|e| e.mode == "040000")
            .filter_map(|e| e.path.rsplit('/').next().map(str::to_string))
            .filter(|name| !golden_tree(git, &r.integration, &format!("{root}/{name}")).1)
            .collect();
        let planned = remeasure_runs(exam, sp, &names);
        for (dir, i) in &planned.goldens {
            let Some(run) = planned.selection.runs.get(*i) else {
                continue;
            };
            let mut c = RemeasureCapture::default();
            c.dir = format!("{SPECIALISTS}/{sp}/proof/{dir}");
            c.item = run.item.clone();
            c.args = run.args.clone();
            c.kept = match r
                .items
                .iter()
                .find(|it| !it.report && it.item.trim() == run.item && it.args == run.args)
            {
                None => "its run is not in the receipt: the directory is kept as it is".into(),
                Some(it) if it.result != ItemResult::Pass => {
                    format!("its run ended {}: the directory is kept as it is", it.result.as_str())
                }
                Some(it) => capture_gap(git, ops, r, it, &c.dir),
            };
            out.push(c);
        }
    }
    out
}

/// Why the passed run `it` of the re-measure `r` captures nothing of the golden directory `dir`, or nothing when it
/// captures it: its manifest does not read or names no file, or it lacks a file the golden holds at the integration
/// head ([`remeasure_captures`]).
fn capture_gap(
    git: &Git,
    ops: &std::path::Path,
    r: &Receipt,
    it: &caster_contracts::proof::ReceiptItem,
    dir: &str,
) -> String {
    let kept = "the directory is kept as it is";
    let Some(run) = run_dir(REMEASURE, &r.subject, &it.evidence) else {
        return format!("its run kept no evidence: {kept}");
    };
    let Ok((_, m)) = manifest_of(ops, REMEASURE, r, it, &run) else {
        return format!("its evidence manifest does not read: {kept}");
    };
    if m.over_cap || m.files.is_empty() {
        return format!("its run kept no evidence: {kept}");
    }
    let prefix = format!("{dir}/");
    for path in golden_tree(git, &r.integration, dir).0 {
        let rel = path.strip_prefix(&prefix).unwrap_or(&path);
        if !m.files.iter().any(|f| f.path == rel) {
            return format!("the capture gives no {rel}, which the golden holds: {kept}");
        }
    }
    String::new()
}

/// The files of each directory `captures` names at `integration`, each marked `baseline` with the item whose run
/// captured it: what the accept of a re-measure replaces ([`goldens_at`] for receipts of [`REMEASURE`]).
fn captured_goldens(git: &Git, integration: &str, captures: &[RemeasureCapture]) -> Vec<ProofShowGolden> {
    let mut out = Vec::new();
    for c in captures {
        for path in golden_tree(git, integration, &c.dir).0 {
            let mut g = ProofShowGolden::default();
            g.item = c.item.clone();
            g.path = path;
            g.baseline = true;
            out.push(g);
        }
    }
    out
}

/// How fingerprint `new` differs from `old`, in a few words: the OS, or the first command whose output changed.
pub(crate) fn fingerprint_change(
    old: &caster_contracts::proof::Fingerprint,
    new: &caster_contracts::proof::Fingerprint,
) -> String {
    let cut = |s: &str| caster_io::text::one_line(s, 60);
    if old.os != new.os {
        return format!("OS {} -> {}", cut(&old.os), cut(&new.os));
    }
    for (i, n) in new.commands.iter().enumerate() {
        match old.commands.get(i) {
            Some(o) if o.command == n.command && o.output == n.output => {}
            Some(o) if o.command == n.command => {
                return format!("`{}`: {} -> {}", cut(&n.command), cut(&o.output), cut(&n.output));
            }
            _ => return format!("the fingerprint commands changed (`{}`)", cut(&n.command)),
        }
    }
    if old.commands.len() != new.commands.len() {
        return "the fingerprint commands changed".into();
    }
    "the fingerprint changed".into()
}

/// The goldens of specialist `s`'s rubric at `integration` ([`goldens_at`]).
fn rubric_goldens(git: &Git, integration: &str, s: &str) -> Vec<ProofShowGolden> {
    use caster_formats::rubric::{RUBRIC_MAX_BYTES, goldens, parse, rubric_path};
    let proof = format!("{SPECIALISTS}/{s}/proof");
    let path = rubric_path(s);
    let regular = git.children(integration, &proof).ok().is_some_and(|entries| {
        entries.iter().any(|e| {
            e.path == path
                && matches!(e.mode.as_str(), "100644" | "100755")
                && e.size.is_some_and(|n| n <= RUBRIC_MAX_BYTES)
        })
    });
    let Some(text) = regular
        .then(|| git.show_file(integration, &path).ok().flatten())
        .flatten()
    else {
        return Vec::new();
    };
    let Ok(names) = goldens(&text) else {
        return Vec::new();
    };
    // The questions come from the strict reading; a rubric that reads only leniently still lists its goldens.
    let items = parse(&text).map(|r| r.item).unwrap_or_default();
    let mut out = Vec::new();
    for g in names {
        let mut named = items.iter().filter(|i| i.golden == g).peekable();
        let repo = format!("{proof}/{g}");
        if named.peek().is_none() {
            let mut x = ProofShowGolden::default();
            x.path = repo.clone();
            out.push(x);
        }
        for i in named {
            let mut x = ProofShowGolden::default();
            x.item = i.id.clone();
            x.question = i.question.clone();
            x.path = repo.clone();
            out.push(x);
        }
    }
    out
}

/// Whether the slice `s`'s class (its plan entry's) is a taste class of its specialist in `cfg` (§3.1, §6.4).
fn taste_class(cfg: &ProjectConfig, s: &SliceState) -> bool {
    let class = s.facts.planned.as_ref().map_or("", |p| p.class.trim());
    !class.is_empty()
        && caster_core::config::specialist_of(cfg, &s.id.raw)
            .and_then(|sp| cfg.specialists.get(sp))
            .and_then(|sec| sec.classes.get(class))
            .is_some_and(|c| c.taste)
}

/// `caster proof show <ID>` of a slice ([`show`]), with its taste class.
pub(crate) fn show_slice(ctx: &Ctx, e: &Evidence, s: &SliceState) -> Result<ProofShow, CasterError> {
    let p = ctx.project()?;
    show(ctx, e, &s.id.raw, taste_class(&p.config, s))
}

/// The goldens the environment's re-measure of receipt `r` captures again ([`remeasure_captures`], those not kept),
/// listed as [`captured_goldens`]; `ops` is the ops dir and `exams` caches the exams by integration head.
fn remeasure_goldens(
    git: &Git,
    ops: &std::path::Path,
    cfg: &ProjectConfig,
    exams: &mut BTreeMap<String, BTreeMap<String, Exam>>,
    r: &Receipt,
) -> Vec<ProofShowGolden> {
    if !full_sha(&r.integration) {
        return Vec::new();
    }
    let at = exams
        .entry(r.integration.clone())
        .or_insert_with(|| exams_at(git, &r.integration).unwrap_or_default());
    let specialists: Vec<String> = remeasured_specialists(git, cfg, at, r).into_keys().collect();
    let captures: Vec<RemeasureCapture> = remeasure_captures(git, ops, at, r, &specialists)
        .into_iter()
        .filter(|c| c.kept.is_empty())
        .collect();
    captured_goldens(git, &r.integration, &captures)
}

/// `caster proof show`: the receipts of `id` that count ([`Receipts::index`] over the ledger of `e` and the step
/// records): a slice's, or the environment's re-measure's ([`REMEASURE`], specialists §6.5); newest first, each run
/// with the threshold of the exam at its receipt's integration head, the name of its evidence directory and the files
/// its manifest lists ([`manifest_of`]), and each receipt with the goldens its rubrics name there ([`goldens_at`]),
/// and for a re-measure the files of each golden directory it captures again ([`remeasure_goldens`]). `taste` is the
/// slice's taste class. Git failing leaves the thresholds and goldens empty, and a manifest that does not read the
/// files, never the receipts out.
pub(crate) fn show(ctx: &Ctx, e: &Evidence, id: &str, taste: bool) -> Result<ProofShow, CasterError> {
    let p = ctx.project()?;
    let receipts = Receipts::index(&e.ledger, &crate::engine::read_steps(&p.ops_dir));
    let git = Git::open_with(&integration_dir(p), git_env(&ctx.env)).ok();
    let mut exams = BTreeMap::new();
    let mut rubrics = GoldenCache::default();
    let mut out = ProofShow::default();
    out.id = id.to_string();
    out.taste = taste;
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
            i.from = from_at(git.as_ref(), &mut exams, &r.integration, &it.item);
            i.report = it.report;
            i.run = run_dir(id, &r.subject, &it.evidence).unwrap_or_default();
            i.note = it.note.clone();
            if !i.run.is_empty()
                && let Ok((_, m)) = manifest_of(&p.ops_dir, id, r, it, &i.run)
            {
                i.over_cap = m.over_cap;
                i.files = m.files;
            }
            v.items.push(i);
        }
        v.goldens = goldens_at(git.as_ref(), &mut rubrics, &r.integration, &r.items);
        if id == REMEASURE
            && let Some(git) = git.as_ref()
        {
            v.goldens
                .extend(remeasure_goldens(git, &p.ops_dir, &p.config, &mut exams, r));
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
/// With `run` [`GOLDEN_RUN`], `file` must be exactly a golden of a receipt of that commit: one its rubrics name, or a
/// file of the current golden of an item it ran in report mode ([`golden_file`]).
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
    if run == GOLDEN_RUN {
        let of_subject: Vec<&caster_contracts::proof::Receipt> = all
            .iter()
            .filter(|(_, r)| r.subject == subject)
            .map(|(_, r)| *r)
            .collect();
        return golden_file(ctx, id, &of_subject, file);
    }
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
    let (bundle, m) = manifest_of(&p.ops_dir, id, r, it, run)?;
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

/// One golden of a receipt among `receipts` (one commit's, newest first) (§7.4): `file` must be exactly a repository
/// path [`goldens_at`] lists for one of them (a golden its rubrics name at its integration head, or a file of the
/// current golden of an item it ran in report mode, §6.5; the newest such receipt is the one read), a regular file in that commit's tree within `[proof] evidence_cap_mb`, read from git
/// there (`git cat-file blob`), never from a work tree; a Git LFS pointer is read from the repository's LFS store and
/// must hash to its oid, as the engine stages it for the reviewer. Its SHA-256 is the bytes'.
fn golden_file(
    ctx: &Ctx,
    id: &str,
    receipts: &[&caster_contracts::proof::Receipt],
    file: &str,
) -> Result<(EvidenceFileOutput, Option<String>), CasterError> {
    let p = ctx.project()?;
    let git = Git::open_with(&integration_dir(p), git_env(&ctx.env))?;
    let mut cache = GoldenCache::default();
    let mut exams = BTreeMap::new();
    let found = receipts.iter().find_map(|r| {
        let mut listed = goldens_at(Some(&git), &mut cache, &r.integration, &r.items);
        if id == REMEASURE {
            listed.extend(remeasure_goldens(&git, &p.ops_dir, &p.config, &mut exams, r));
        }
        listed.into_iter().find(|g| g.path == file).map(|g| (*r, g))
    });
    let Some((r, g)) = found else {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("{file:?} is no golden of {id}'s receipts: `caster proof show {id}` lists them"),
        ));
    };
    let at = r.integration.get(..8).unwrap_or(&r.integration);
    let denied = |why: String| evidence_refused(ErrorCode::PolicyDenied, why);
    let cap = u64::from(p.config.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    let parent = file.rsplit_once('/').map_or("", |(d, _)| d);
    let size = git
        .children(&r.integration, parent)?
        .into_iter()
        .find(|e| e.path == file && matches!(e.mode.as_str(), "100644" | "100755"))
        .map(|e| e.size.unwrap_or(u64::MAX));
    let bytes = match size {
        None => None,
        Some(n) if n > cap => {
            return Err(denied(format!(
                "the golden {file} is over the {} MB evidence cap",
                p.config.proof.evidence_cap_mb
            )));
        }
        Some(_) => git.show_bytes(&r.integration, file)?,
    };
    let Some(bytes) = bytes else {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("the golden {file} is no file at {at}"),
        ));
    };
    let bytes = match lfs_oid(&bytes) {
        Some(oid) => lfs_object(&git, &oid, file, cap)?,
        None => bytes,
    };
    let mut out = EvidenceFileOutput::default();
    out.id = id.to_string();
    out.subject = r.subject.clone();
    out.run = GOLDEN_RUN.to_string();
    out.item = g.item.clone();
    out.path = g.path.clone();
    out.sha256 = caster_io::fsx::sha256_hex(&bytes);
    out.bytes = bytes.len() as u64;
    out.content_base64 = base64(&bytes);
    let as_text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0'));
    Ok((out, as_text))
}

/// The SHA-256 a Git LFS pointer names, when the bytes are one: a spec line, then an `oid sha256:` line (the
/// engine's reading, `caster_engine::evidence`).
fn lfs_oid(bytes: &[u8]) -> Option<String> {
    const HEADS: [&str; 2] = [
        "version https://git-lfs.github.com/spec/",
        "version https://hawser.github.com/spec/",
    ];
    if bytes.len() > 1024 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !HEADS.iter().any(|h| text.starts_with(h)) {
        return None;
    }
    text.lines()
        .find_map(|l| l.strip_prefix("oid sha256:"))
        .map(str::trim)
        .filter(|o| o.len() == 64 && o.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .map(str::to_string)
}

/// A Git LFS object from the repository's store (`<git common dir>/lfs/objects/`): a regular file, never a link, of
/// at most `cap` bytes that hashes to its oid. One not fetched is not found.
fn lfs_object(git: &Git, oid: &str, golden: &str, cap: u64) -> Result<Vec<u8>, CasterError> {
    let path = git
        .common_dir()?
        .join("lfs")
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    let size = std::fs::symlink_metadata(&path)
        .ok()
        .filter(|m| m.is_file() && !caster_io::fsx::is_link(m))
        .map(|m| m.len());
    let Some(size) = size else {
        return Err(evidence_refused(
            ErrorCode::NotFound,
            format!("the golden {golden} is a Git LFS object this repository has not fetched"),
        ));
    };
    if size > cap {
        return Err(evidence_refused(
            ErrorCode::PolicyDenied,
            format!("the golden {golden} is over {cap} bytes"),
        ));
    }
    let bytes = read_capped(&path, cap)?;
    if caster_io::fsx::sha256_hex(&bytes) != oid {
        return Err(evidence_refused(
            ErrorCode::PolicyDenied,
            format!("the Git LFS object of the golden {golden} does not hash to its oid"),
        ));
    }
    Ok(bytes)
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
    use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

    fn at(d: (i32, u32, u32), h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(d.0, d.1, d.2)
            .and_then(|d| d.and_hms_opt(h, m, 0))
            .expect("a date")
    }

    fn window(text: &str) -> NightWindow {
        NightWindow::parse(text).expect("reads").expect("a window")
    }

    #[test]
    fn night_window_reads_hh_mm_and_refuses_the_rest() {
        assert_eq!(NightWindow::parse(""), Ok(None));
        assert_eq!(NightWindow::parse("  "), Ok(None));
        let w = window("01:00-07:00");
        assert_eq!(
            (w.start, w.end),
            (
                NaiveTime::from_hms_opt(1, 0, 0).expect("t"),
                NaiveTime::from_hms_opt(7, 0, 0).expect("t")
            )
        );
        assert_eq!(window(" 23:30 - 05:00 "), window("23:30-05:00"));
        for bad in [
            "1:00-07:00",
            "01:00",
            "01:00-07",
            "25:00-07:00",
            "01:60-07:00",
            "01h00-07h00",
            "night",
        ] {
            let e = NightWindow::parse(bad).expect_err(bad);
            assert!(e.contains("HH:MM-HH:MM"), "{bad}: {e}");
        }
        let e = NightWindow::parse("02:00-02:00").expect_err("empty");
        assert!(e.contains("empty window"), "{e}");
    }

    #[test]
    fn night_window_opens_across_midnight() {
        let d = (2026, 12, 5);
        let w = window("23:00-02:00");
        assert_eq!(w.opened(at(d, 22, 59)), None);
        assert_eq!(w.opened(at(d, 23, 0)), Some(at(d, 23, 0)));
        assert_eq!(w.opened(at(d, 23, 59)), Some(at(d, 23, 0)));
        // After midnight the window is still the one that opened the day before.
        assert_eq!(w.opened(at((2026, 12, 6), 1, 59)), Some(at(d, 23, 0)));
        assert_eq!(w.opened(at((2026, 12, 6), 2, 0)), None);
        let w = window("01:00-07:00");
        assert_eq!(w.opened(at(d, 0, 59)), None);
        assert_eq!(w.opened(at(d, 1, 0)), Some(at(d, 1, 0)));
        assert_eq!(w.opened(at(d, 6, 59)), Some(at(d, 1, 0)));
        assert_eq!(w.opened(at(d, 7, 0)), None);
    }

    /// The local wall clock, minute by minute, of a zone whose offset from UTC goes from `before` to `after` hours at
    /// `switch` (UTC): what a daylight-saving change shows the window.
    fn wall(from: NaiveDateTime, minutes: i64, switch: NaiveDateTime, before: i64, after: i64) -> Vec<NaiveDateTime> {
        (0..minutes)
            .map(|m| {
                let utc = from + chrono::Duration::minutes(m);
                let off = if utc < switch { before } else { after };
                utc + chrono::Duration::hours(off)
            })
            .collect()
    }

    #[test]
    fn night_window_keeps_both_dst_edges() {
        // Spring forward (02:00 local becomes 03:00, at 01:00 UTC, +1 to +2): a window that starts in the skipped
        // hour opens at the jump; one that ends in it closes at the jump.
        let day = (2026, 3, 29);
        let clock = wall(at(day, 0, 0), 180, at(day, 1, 0), 1, 2);
        assert!(clock.contains(&at(day, 1, 59)) && clock.contains(&at(day, 3, 0)));
        assert!(
            !clock
                .iter()
                .any(|t| t.time() >= NaiveTime::from_hms_opt(2, 0, 0).expect("t") && *t < at(day, 3, 0))
        );
        let starts_in_gap = window("02:30-06:00");
        let first = clock
            .iter()
            .find(|t| starts_in_gap.opened(**t).is_some())
            .expect("it opens that night");
        assert_eq!(*first, at(day, 3, 0));
        assert_eq!(starts_in_gap.opened(*first), Some(at(day, 2, 30)));
        let ends_in_gap = window("01:00-02:30");
        assert_eq!(ends_in_gap.opened(at(day, 1, 59)), Some(at(day, 1, 0)));
        assert_eq!(ends_in_gap.opened(at(day, 3, 0)), None);
        // Fall back (03:00 local becomes 02:00, at 01:00 UTC, +2 to +1): the repeated hour opens the same window
        // twice, with one opening, so a run in its first pass counts for the second.
        let day = (2026, 10, 25);
        let clock = wall(at(day, 0, 0), 180, at(day, 1, 0), 2, 1);
        let w = window("02:00-02:30");
        let open: Vec<NaiveDateTime> = clock.iter().filter(|t| w.opened(**t).is_some()).copied().collect();
        assert_eq!(open.len(), 60, "two passes of 30 minutes");
        assert!(open.iter().all(|t| w.opened(*t) == Some(at(day, 2, 0))));
        let ran = vec![("a".repeat(40), Some(at(day, 2, 10)))];
        assert!(
            !night_due(w.opened(at(day, 2, 5)), &"b".repeat(40), &ran),
            "the second pass is the same night"
        );
        // The window's end in the repeated hour: closed after its first pass, then open again with the opening of the
        // night before midnight.
        let w = window("23:00-02:30");
        let open: Vec<NaiveDateTime> = clock.iter().filter(|t| w.opened(**t).is_some()).copied().collect();
        assert!(open.iter().all(|t| w.opened(*t) == Some(at((2026, 10, 24), 23, 0))));
    }

    #[test]
    fn night_due_needs_a_new_head_and_one_run_a_night() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let opened = Some(at((2026, 12, 5), 1, 0));
        // No receipt yet: due while the window is open, never outside it.
        assert!(night_due(opened, &a, &[]));
        assert!(!night_due(None, &a, &[]));
        // The newest receipt measured this head: nothing changed, nothing runs.
        let last_night = Some(at((2026, 12, 4), 1, 5));
        assert!(!night_due(opened, &a, &[(a.clone(), last_night)]));
        // The head moved since: due, unless a receipt was already recorded tonight.
        assert!(night_due(opened, &b, &[(a.clone(), last_night)]));
        assert!(!night_due(
            opened,
            &b,
            &[(a.clone(), last_night), (a.clone(), Some(at((2026, 12, 5), 1, 30)))]
        ));
        // An older receipt of this head does not count: only the newest is compared.
        assert!(night_due(
            opened,
            &a,
            &[(a.clone(), last_night), (b.clone(), last_night)]
        ));
    }

    /// Specialists §8: the engine queues each due proof that takes a machine lease at its pair and keeps its time; an
    /// act lets go only what was queued at or before it, by day, and the night window lets everything go; a new lane
    /// or integration head is a new job, queued afresh, which the earlier act does not let go; a stopped specialist's
    /// proof is not queued.
    #[test]
    fn machine_act_lets_go_only_what_was_queued_before_it() {
        let t = |m: i64| chrono::DateTime::<chrono::Utc>::UNIX_EPOCH + chrono::Duration::minutes(m);
        let (l1, l2, i1) = ("1".repeat(40), "2".repeat(40), "a".repeat(40));
        let mut v = ProofView {
            integration: i1.clone(),
            ..ProofView::default()
        };
        let due = |lane: &str| Due {
            lane_head: lane.to_string(),
            ..Due::default()
        };
        v.due.insert("G1-S1".into(), due(&l1));
        v.due.insert("G1-S2".into(), due(&l1));
        let mut leases = crate::Leases::default();
        let takes = |t: &[&str]| {
            t.iter()
                .map(|s| s.to_string())
                .collect::<std::collections::BTreeSet<_>>()
        };
        leases.proofs.insert("G1-S1".into(), takes(&[crate::MACHINE_DISPLAY]));
        // A proof on no machine lease is never queued.
        leases.proofs.insert("G1-S2".into(), takes(&["src/**"]));
        let q = machine_queue(&v, &leases, |_| false, &[], t(10));
        assert_eq!(q.len(), 1, "{q:#?}");
        assert_eq!((q[0].slice.as_str(), q[0].since), ("G1-S1", Some(t(10))));
        assert_eq!(
            (q[0].lane_head.as_str(), q[0].integration.as_str()),
            (l1.as_str(), i1.as_str())
        );
        // Kept at the same pair, whenever the engine looks again.
        assert_eq!(machine_queue(&v, &leases, |_| false, &q, t(20)), q);
        v.machine.queue = q.clone();
        // No act, or an act recorded before it was queued: it waits. An act at or after its queueing lets it go.
        assert!(!v.machine_free("G1-S1"));
        v.machine.at = Some(t(9));
        assert!(!v.machine_free("G1-S1"), "a stale act lets go no later queue");
        v.machine.at = Some(t(10));
        assert!(v.machine_free("G1-S1"));
        // A new lane head: a new job, queued at the next look, which the act before it does not let go.
        v.due.insert("G1-S1".into(), due(&l2));
        assert!(!v.machine_free("G1-S1"), "the old entry names the old pair");
        let q2 = machine_queue(&v, &leases, |_| false, &q, t(30));
        assert_eq!((q2[0].lane_head.as_str(), q2[0].since), (l2.as_str(), Some(t(30))));
        v.machine.queue = q2.clone();
        assert!(!v.machine_free("G1-S1"));
        // Let go at its pair; a new integration head is a new job too, which that act does not let go.
        v.machine.at = Some(t(30));
        assert!(v.machine_free("G1-S1"));
        v.integration = "b".repeat(40);
        assert!(!v.machine_free("G1-S1"), "the old entry names the old integration head");
        let q3 = machine_queue(&v, &leases, |_| false, &q2, t(35));
        assert_eq!(
            (q3[0].integration.as_str(), q3[0].since),
            (v.integration.as_str(), Some(t(35)))
        );
        v.machine.queue = q3.clone();
        assert!(!v.machine_free("G1-S1"));
        // A stopped specialist's proof is not queued.
        assert!(machine_queue(&v, &leases, |id| id == "G1-S1", &q3, t(36)).is_empty());
        // The night window lets every machine proof go, queued or not.
        v.night.opened = Some(
            chrono::NaiveDate::from_ymd_opt(2026, 12, 5)
                .and_then(|d| d.and_hms_opt(1, 0, 0))
                .unwrap(),
        );
        assert!(v.machine_free("G1-S1") && v.machine_free("G1-S3"));
        // A slice no longer due leaves the queue.
        v.due.clear();
        assert!(machine_queue(&v, &leases, |_| false, &v.machine.queue, t(40)).is_empty());
    }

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
