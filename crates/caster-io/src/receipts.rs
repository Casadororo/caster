//! The proof receipts that count (docs/design/specialists.md §7.3, §7.9, R-SPEC-03): one reading of the ledger's
//! `proof.ran` lines for every reader, so `next`, the engine, the merge's `PROOF_MISSING` and `PROOF_STALE`, a
//! review's proof findings and the ratchet's noise floors never disagree on which receipt stands.
//!
//! Lane code can append a line to the ledger (§7.9), so a `proof.ran` line counts only when its `step` names a done
//! proof step record of the same slice that measured the same lane head and integration head and holds the line's
//! digest ([`Receipts::index`], [`receipt_digest`]): a line appended under a real step's name with other content, a
//! newer `passed` among them, counts for nothing. The step records are writable by lane code too: the check raises
//! the bar, it does not close it.
//!
//! A slice whose proof failed in two proof-and-fix rounds since it last passed is blocked ([`blocked`], §5.4).
//!
//! The kill tables (`ratchet.ran`, §7.6) count the same way, by the digest the step record holds of the line
//! ([`KillTables::index`], [`kill_table_digest`]).
//!
//! It lives here, under the tier-3 crates, because `caster-state` (`next`, the engine's view), `caster-merge` (the
//! merge gate, `review record`) and `caster-hooks` (the reviewer's record) may not depend on each other.

use crate::gitx::Git;
use caster_contracts::CasterError;
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::proof::{Fingerprint, ItemResult, KillTable, Receipt, ReceiptLabel};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::path::Path;

/// The digest a proof step record keeps of the receipt it recorded (`StepProof::receipt`): the SHA-256 of the
/// receipt's JSON as the ledger holds it, so the engine's line and a reader's parse of it give the same digest.
pub fn receipt_digest(r: &Receipt) -> String {
    crate::fsx::sha256_hex(&serde_json::to_vec(r).unwrap_or_default())
}

/// The SHA-256 of a fingerprint's JSON: two steps measured under the same fingerprint when their digests are equal,
/// and a specialist's goldens carry another one than a step's when the digest of its `env.toml`'s differs
/// (docs/design/specialists.md §6.5).
pub fn fingerprint_digest(f: &Fingerprint) -> String {
    crate::fsx::sha256_hex(&serde_json::to_vec(f).unwrap_or_default())
}

/// Whether fingerprint `f` was not measured whole (docs/design/specialists.md §6.5): no OS, or a command that gave no
/// output of its own, which `caster_flow::proof::ProofTrees::fingerprint` records in its place as `not found on the
/// proof PATH`, `cannot start: ...`, `timed out`, `exit <code>: ...` or `killed: ...`. Such a fingerprint excuses no
/// run as `env_changed`, asks for no re-measure and is never recorded for goldens: a slow or missing tool is no new
/// environment. An output that only looks like a failure counts as one, which errs toward judging.
pub fn fingerprint_failed(f: &Fingerprint) -> bool {
    f.os.trim().is_empty()
        || f.commands.iter().any(|c| {
            let o = c.output.trim();
            o == "not found on the proof PATH"
                || o == "timed out"
                || o.starts_with("cannot start:")
                || o.starts_with("killed:")
                || o.strip_prefix("exit ")
                    .and_then(|r| r.split_once(':'))
                    .is_some_and(|(code, _)| {
                        let code = code.strip_prefix('-').unwrap_or(code);
                        !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit())
                    })
        })
}

/// The receipts that count ([`Receipts::index`]), by slice, in ledger order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Receipts {
    by_slice: BTreeMap<String, Vec<Receipt>>,
    /// The time each receipt's line was recorded, in the same order as `by_slice`'s.
    times: BTreeMap<String, Vec<DateTime<Utc>>>,
}

/// Where a slice's receipts stand for its lane head against the integration head ([`Receipts::standing`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Standing<'a> {
    /// No receipt counts for the lane head.
    None,
    /// The newest receipt for the pair (lane head, integration head).
    Current(&'a Receipt),
    /// None for the pair: the newest for the lane head, measured on an older integration head, with the paths the
    /// integration branch changed since (`<older>..<head>`, both sides of a rename); `None` when the integration
    /// head does not hold the older one (the branch was rewritten), which nothing measured.
    Older {
        receipt: &'a Receipt,
        moved: Option<Vec<String>>,
    },
}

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
        let mut out = Self::default();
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
                out.by_slice.entry(r.id.clone()).or_default().push(r.clone());
                out.times.entry(r.id.clone()).or_default().push(line.ts);
            }
        }
        out
    }

    /// Indexes the receipts that count in the ops dir `ops`: its ledger's `proof.ran` lines and the engine's step
    /// records ([`Receipts::index`]). A steps directory that is there and cannot be listed is an error
    /// (`crate::opsfs::read_steps_checked`), never "no receipt counts".
    pub fn read(ops: &Path) -> Result<Self, CasterError> {
        let f = crate::ledger::Filter {
            kinds: vec!["proof.ran".into()],
            ..Default::default()
        };
        let lines = crate::ledger::Ledger::open(ops)?.read(&f)?;
        Ok(Self::index(&lines, &crate::opsfs::read_steps_checked(ops)?))
    }

    /// Every receipt of `slice` that counts, oldest first (what blocks a slice, specialists §5.4).
    pub fn of(&self, slice: &str) -> &[Receipt] {
        self.by_slice.get(slice).map_or(&[], Vec::as_slice)
    }

    /// The newest receipt of `slice` at `lane_head` measured on `integration`.
    pub fn for_pair(&self, slice: &str, lane_head: &str, integration: &str) -> Option<&Receipt> {
        self.of(slice)
            .iter()
            .rev()
            .find(|r| r.lane_head == lane_head && r.integration == integration)
    }

    /// The newest receipt of `slice` at `lane_head`, on any integration head.
    pub fn latest(&self, slice: &str, lane_head: &str) -> Option<&Receipt> {
        self.of(slice).iter().rev().find(|r| r.lane_head == lane_head)
    }

    /// The newest receipt of `slice` at `lane_head` that judged it, on any integration head: `passed` or `failed`,
    /// never `claimed`, which proves nothing and so neither passes nor hides an older failure (what a review's proof
    /// findings come from, `caster_formats::review::add_proof_findings`, and what makes a review stale).
    pub fn judged(&self, slice: &str, lane_head: &str) -> Option<&Receipt> {
        self.of(slice)
            .iter()
            .rev()
            .find(|r| r.lane_head == lane_head && r.label != ReceiptLabel::Claimed)
    }

    /// Every receipt that counts, by slice, in ledger order within each.
    pub fn all(&self) -> impl Iterator<Item = &Receipt> {
        self.by_slice.values().flatten()
    }

    /// The receipt that counts recorded last, of any slice or step, whose fingerprint was measured whole
    /// ([`fingerprint_failed`]; the latest of equal times in ledger order within its slice): the environment the
    /// newest proof step measured in (docs/design/specialists.md §6.5).
    pub fn newest(&self) -> Option<&Receipt> {
        self.by_slice
            .iter()
            .flat_map(|(slice, rs)| {
                let times = self.times.get(slice).map_or(&[][..], Vec::as_slice);
                times.iter().zip(rs)
            })
            .filter(|(_, r)| !fingerprint_failed(&r.fingerprint))
            .max_by_key(|(t, _)| **t)
            .map(|(_, r)| r)
    }

    /// Whether a receipt of `slice` that counts was measured under the fingerprint whose digest is `digest`, measured
    /// whole ([`fingerprint_failed`]): with `slice` the environment's re-measure, whether the engine measured that
    /// environment on the integration head itself (docs/design/specialists.md §6.5).
    pub fn measured_under(&self, slice: &str, digest: &str) -> bool {
        self.of(slice)
            .iter()
            .any(|r| !fingerprint_failed(&r.fingerprint) && fingerprint_digest(&r.fingerprint) == digest)
    }

    /// Every receipt of `slice` that counts, on any lane head, newest first (the reverse of the ledger's order), each
    /// with the time its line was recorded: what `caster proof show` lists.
    pub fn of_slice(&self, slice: &str) -> Vec<(DateTime<Utc>, &Receipt)> {
        let times = self.times.get(slice).map_or(&[][..], Vec::as_slice);
        times.iter().copied().zip(self.of(slice)).rev().collect()
    }

    /// Where `slice`'s receipts stand for `lane_head` against the integration head `head` (full SHAs): the receipt for
    /// the pair, else the newest one for the lane head on an older integration head with what the integration branch
    /// changed since, read with `git` (`caster_core::proof::stale` judges whether it still stands).
    pub fn standing(&self, git: &Git, slice: &str, lane_head: &str, head: &str) -> Result<Standing<'_>, CasterError> {
        if let Some(r) = self.for_pair(slice, lane_head, head) {
            return Ok(Standing::Current(r));
        }
        let Some(r) = self.latest(slice, lane_head) else {
            return Ok(Standing::None);
        };
        let older = r.integration.trim();
        let held = !older.is_empty()
            && !older.starts_with('-')
            && older.bytes().all(|b| b.is_ascii_hexdigit())
            && git.is_ancestor(older, head).unwrap_or(false);
        let moved = if held {
            Some(git.changed_paths(&format!("{older}..{head}"))?)
        } else {
            None
        };
        Ok(Standing::Older { receipt: r, moved })
    }
}

/// The digest a proof step record keeps of the kill table it recorded (`StepProof::kill_table`): the SHA-256 of the
/// table's JSON as the ledger holds it, as [`receipt_digest`] is a receipt's. Empty when the table does not
/// serialize, which no record's digest matches ([`KillTables::index`]).
pub fn kill_table_digest(t: &KillTable) -> String {
    serde_json::to_vec(t)
        .map(|b| crate::fsx::sha256_hex(&b))
        .unwrap_or_default()
}

/// The kill tables that count ([`KillTables::index`]), by slice, in ledger order: what the merge's `RATCHET` reads for
/// a slice that changes exam data, and what tells `next` and the engine that a slice's table already ran.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KillTables {
    by_slice: BTreeMap<String, Vec<KillTable>>,
}

impl KillTables {
    /// Indexes the `ratchet.ran` lines of `ledger` that count: each whose `step` names a done proof step of `steps`
    /// with the same slice, lane head and integration head, whose record holds the line's [`kill_table_digest`]. Lane
    /// code can append a line to the ledger (§7.9): one appended under a real step's name with other content, a
    /// passing table among them, counts for nothing.
    pub fn index(ledger: &[LedgerLine], steps: &[StepRecord]) -> Self {
        let done: BTreeMap<&str, &StepRecord> = steps
            .iter()
            .filter(|s| s.kind == StepKind::Proof && s.state == StepState::Done)
            .map(|s| (s.step.as_str(), s))
            .collect();
        let mut out = Self::default();
        for line in ledger {
            let Event::RatchetRan(t) = &line.event else {
                continue;
            };
            let backed = done.get(t.step.as_str()).is_some_and(|s| {
                s.slice.as_deref() == Some(t.id.as_str())
                    && s.proof.as_ref().is_some_and(|p| {
                        p.lane_head == t.lane_head
                            && p.integration == t.integration
                            && !p.kill_table.is_empty()
                            && p.kill_table == kill_table_digest(t)
                    })
            });
            if backed && !t.lane_head.is_empty() {
                out.by_slice.entry(t.id.clone()).or_default().push(t.clone());
            }
        }
        out
    }

    /// Indexes the kill tables that count in the ops dir `ops`, as [`Receipts::read`] does the receipts.
    pub fn read(ops: &Path) -> Result<Self, CasterError> {
        let f = crate::ledger::Filter {
            kinds: vec!["ratchet.ran".into()],
            ..Default::default()
        };
        let lines = crate::ledger::Ledger::open(ops)?.read(&f)?;
        Ok(Self::index(&lines, &crate::opsfs::read_steps_checked(ops)?))
    }

    /// Every table of `slice` that counts, oldest first.
    pub fn of(&self, slice: &str) -> &[KillTable] {
        self.by_slice.get(slice).map_or(&[], Vec::as_slice)
    }

    /// The table of `slice` the merge judges for the pair (`lane_head`, `integration`): a table on an older
    /// integration head ran its instruments, operators and goldens, so it never counts after the head moves. Of the
    /// tables that count for the pair, the first that does not pass, else the newest: the order of the ledger's lines
    /// is lane code's to change (§7.9), so an older passing table copied after a failing one decides nothing.
    pub fn for_pair(&self, slice: &str, lane_head: &str, integration: &str) -> Option<&KillTable> {
        let pair = self
            .of(slice)
            .iter()
            .filter(|t| t.lane_head == lane_head && t.integration == integration);
        let mut newest = None;
        for t in pair {
            if !t.passed() {
                return Some(t);
            }
            newest = Some(t);
        }
        newest
    }
}

/// A slice blocked by its proof (docs/design/specialists.md §5.4): after its newest `passed` receipt (or from its
/// first), receipts labelled `failed` measured two lane heads or more, two proof-and-fix rounds. A `claimed` receipt
/// proves nothing: it neither lifts the block nor counts as a round; a re-run on a moved integration head at the
/// same lane head is no new round either. A `passed` receipt lifts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Blocked {
    /// The slice.
    pub id: String,
    /// The lane heads whose proof failed since the slice last passed, in the order they first failed: two or more.
    pub heads: Vec<String>,
    /// The runs of the newest failed receipt that did not pass (a run in report mode, or an unarmed run of the
    /// specialist's own preparation, aside), as `<item>[ (<args>)]: <result>`.
    pub failing: Vec<String>,
    /// Whether the engine has raised the owner card of this block (`caster_state::proof::blocked_title`); set by
    /// caster-state, which reads the questions and the ledger.
    pub carded: bool,
}

/// The slice's block, from its receipts that count in ledger order ([`Receipts::of`]); `None` when it is not
/// blocked. `next`, the engine's plan and the merge's proof gate read it.
pub fn blocked(id: &str, receipts: &[Receipt]) -> Option<Blocked> {
    let since = receipts
        .iter()
        .rposition(|r| r.label == ReceiptLabel::Passed)
        .map_or(0, |i| i + 1);
    let failed: Vec<&Receipt> = receipts[since..]
        .iter()
        .filter(|r| r.label == ReceiptLabel::Failed)
        .collect();
    let mut heads: Vec<String> = Vec::new();
    for r in &failed {
        if !heads.iter().any(|h| h == &r.lane_head) {
            heads.push(r.lane_head.clone());
        }
    }
    if heads.len() < 2 {
        return None;
    }
    let failing = failed
        .last()
        .map(|r| {
            r.items
                .iter()
                .filter(|i| {
                    !i.report && !i.preparation && !matches!(i.result, ItemResult::Pass | ItemResult::EnvChanged)
                })
                .map(|i| {
                    let args: Vec<String> = i.args.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    if args.is_empty() {
                        format!("{}: {}", i.item, i.result.as_str())
                    } else {
                        format!("{} ({}): {}", i.item, args.join(", "), i.result.as_str())
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Blocked {
        id: id.to_string(),
        heads,
        failing,
        carded: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::engine::StepProof;
    use caster_contracts::ledger::Source;

    fn line(r: &Receipt) -> LedgerLine {
        LedgerLine::new(chrono::Utc::now(), Source::engine(), Event::ProofRan(r.clone()))
    }

    fn receipt(step: &str, lane: &str, integration: &str) -> Receipt {
        let mut r = Receipt::default();
        r.id = "A1-S1".into();
        r.step = step.into();
        r.lane_head = lane.into();
        r.integration = integration.into();
        r
    }

    fn record(r: &Receipt) -> StepRecord {
        let mut s = StepRecord::default();
        s.step = r.step.clone();
        s.kind = StepKind::Proof;
        s.state = StepState::Done;
        s.slice = Some(r.id.clone());
        let mut p = StepProof::default();
        p.lane_head = r.lane_head.clone();
        p.integration = r.integration.clone();
        p.receipt = receipt_digest(r);
        s.proof = Some(p);
        s
    }

    #[test]
    fn io_receipts_count_only_with_the_record_holding_their_digest() {
        let old = receipt("s1", "aaaa", "1111");
        let new = receipt("s2", "aaaa", "2222");
        let mut forged = new.clone();
        forged.label = caster_contracts::proof::ReceiptLabel::Passed;
        let mut other_slice = record(&old);
        other_slice.step = "s3".into();
        other_slice.slice = Some("A1-S2".into());
        let ledger = [line(&old), line(&new), line(&forged)];
        let idx = Receipts::index(&ledger, &[record(&old), record(&new), other_slice]);
        assert_eq!(
            idx.for_pair("A1-S1", "aaaa", "2222"),
            Some(&new),
            "the forged newer line does not count"
        );
        assert_eq!(idx.for_pair("A1-S1", "aaaa", "1111"), Some(&old));
        assert_eq!(idx.latest("A1-S1", "aaaa"), Some(&new));
        assert_eq!(idx.all().count(), 2, "{idx:?}");
        // A record that is not done, or of another kind, backs nothing.
        let mut running = record(&old);
        running.state = StepState::Running;
        assert_eq!(Receipts::index(&[line(&old)], &[running]), Receipts::default());
        // A slice's receipts keep ledger order; a newer `claimed` one is the latest but judged nothing.
        let mut claimed = receipt("s4", "aaaa", "3333");
        claimed.label = ReceiptLabel::Claimed;
        let idx = Receipts::index(
            &[line(&old), line(&new), line(&claimed)],
            &[record(&old), record(&new), record(&claimed)],
        );
        let steps: Vec<&str> = idx.of("A1-S1").iter().map(|r| r.step.as_str()).collect();
        assert_eq!(steps, ["s1", "s2", "s4"]);
        assert_eq!(idx.latest("A1-S1", "aaaa"), Some(&claimed));
        assert_eq!(idx.judged("A1-S1", "aaaa"), Some(&new));
        assert!(idx.of("A1-S2").is_empty());
    }

    #[test]
    fn io_blocked_lists_no_unarmed_run_of_own_preparation() {
        // Two failed rounds block the slice; the runs it lists leave out an unarmed run of the specialist's own
        // preparation (specialists §6.2), which failed nothing.
        let run = |item: &str, result: ItemResult, preparation: bool| {
            let mut i = caster_contracts::proof::ReceiptItem::default();
            i.item = item.into();
            i.result = result;
            i.preparation = preparation;
            i
        };
        let mut first = receipt("s1", "aaaa", "1111");
        first.label = ReceiptLabel::Failed;
        let mut second = receipt("s2", "bbbb", "1111");
        second.label = ReceiptLabel::Failed;
        second.items = vec![
            run("a1.capture", ItemResult::NotArmed, true),
            run("a1.edge", ItemResult::Fail, false),
            run("a1.other", ItemResult::NotArmed, false),
        ];
        let b = blocked("A1-S1", &[first, second]).expect("blocked");
        assert_eq!(b.failing, ["a1.edge: fail", "a1.other: not_armed"]);
    }

    #[test]
    fn io_receipts_read_refuses_steps_it_cannot_list() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Receipts::read(dir.path()).unwrap(),
            Receipts::default(),
            "no steps dir: none"
        );
        let steps = crate::opsfs::steps_dir(dir.path());
        std::fs::create_dir_all(steps.parent().unwrap()).unwrap();
        std::fs::write(&steps, "not a directory\n").unwrap();
        let e = Receipts::read(dir.path()).unwrap_err();
        assert_eq!(e.code, caster_contracts::ErrorCode::Io, "{e:?}");
    }

    #[test]
    fn io_receipts_of_a_slice_are_newest_first_across_lane_heads() {
        // Lane head `ffff` sorts after `aaaa`, yet its receipt is the older one: the ledger's order wins.
        let first = receipt("s1", "ffff", "1111");
        let second = receipt("s2", "aaaa", "1111");
        let third = receipt("s3", "ffff", "2222");
        let mut other = receipt("s4", "aaaa", "1111");
        other.id = "A1-S2".into();
        let ledger = [line(&first), line(&second), line(&other), line(&third)];
        let idx = Receipts::index(
            &ledger,
            &[record(&first), record(&second), record(&third), record(&other)],
        );
        let steps: Vec<&str> = idx.of_slice("A1-S1").iter().map(|(_, r)| r.step.as_str()).collect();
        assert_eq!(steps, ["s3", "s2", "s1"]);
        assert_eq!(idx.of_slice("A1-S1")[0].0, ledger[3].ts, "each with its line's time");
        assert!(idx.of_slice("A1-S3").is_empty());
    }

    fn table(step: &str, lane: &str, integration: &str, ok: bool) -> KillTable {
        let mut row = caster_contracts::proof::KillRow::default();
        row.item = "a1.edge".into();
        row.against = "known-bad/a1.edge/thin".into();
        row.ok = ok;
        let mut t = KillTable::default();
        t.id = "A1-S1".into();
        t.step = step.into();
        t.lane_head = lane.into();
        t.integration = integration.into();
        t.rows = vec![row];
        t
    }

    fn table_line(t: &KillTable) -> LedgerLine {
        LedgerLine::new(chrono::Utc::now(), Source::engine(), Event::RatchetRan(t.clone()))
    }

    fn table_record(t: &KillTable) -> StepRecord {
        let mut s = StepRecord::default();
        s.step = t.step.clone();
        s.kind = StepKind::Proof;
        s.state = StepState::Done;
        s.slice = Some(t.id.clone());
        let mut p = StepProof::default();
        p.lane_head = t.lane_head.clone();
        p.integration = t.integration.clone();
        p.kill_table = kill_table_digest(t);
        s.proof = Some(p);
        s
    }

    #[test]
    fn io_kill_tables_count_only_with_the_record_holding_their_digest() {
        let good = table("s1", "L1", "I1", true);
        let rec = table_record(&good);
        // Another content under the step's name (a row flipped to ok), another slice, a record not done or of
        // another kind, or one holding the receipt's digest only: none counts.
        let mut forged = table("s1", "L1", "I1", false);
        forged.rows[0].ok = true;
        forged.rows[0].note = "forged".into();
        let mut other_slice = rec.clone();
        other_slice.slice = Some("A1-S2".into());
        let mut running = rec.clone();
        running.state = StepState::Running;
        let mut build = rec.clone();
        build.kind = StepKind::Build;
        let mut no_digest = rec.clone();
        no_digest.proof.as_mut().unwrap().kill_table = String::new();
        let mut other_pair = rec.clone();
        other_pair.proof.as_mut().unwrap().integration = "I0".into();
        for steps in [other_slice, running, build, no_digest, other_pair] {
            let t = KillTables::index(&[table_line(&good)], &[steps]);
            assert!(t.of("A1-S1").is_empty(), "{t:?}");
        }
        let t = KillTables::index(&[table_line(&forged)], std::slice::from_ref(&rec));
        assert!(t.of("A1-S1").is_empty(), "{t:?}");
        let t = KillTables::index(&[table_line(&good)], std::slice::from_ref(&rec));
        assert_eq!(t.for_pair("A1-S1", "L1", "I1"), Some(&good));
        // A table of another integration head is not the pair's.
        assert_eq!(t.for_pair("A1-S1", "L1", "I2"), None);
        assert_eq!(t.for_pair("A1-S1", "L2", "I1"), None);
    }

    #[test]
    fn io_kill_tables_failing_table_of_the_pair_wins_over_order() {
        let (pass, fail) = (table("s1", "L1", "I1", true), table("s2", "L1", "I1", false));
        let steps = [table_record(&pass), table_record(&fail)];
        // The engine's failing table, then the older passing one copied after it.
        let t = KillTables::index(&[table_line(&pass), table_line(&fail), table_line(&pass)], &steps);
        assert_eq!(t.of("A1-S1").len(), 3);
        assert_eq!(t.for_pair("A1-S1", "L1", "I1"), Some(&fail));
        let newer = table("s3", "L1", "I1", true);
        let steps = [table_record(&pass), table_record(&newer)];
        let t = KillTables::index(&[table_line(&pass), table_line(&newer)], &steps);
        assert_eq!(t.for_pair("A1-S1", "L1", "I1"), Some(&newer));
    }

    #[test]
    fn fingerprint_failed_reads_the_flow_failure_texts() {
        use caster_contracts::proof::FingerprintLine;
        let of = |os: &str, outputs: &[&str]| {
            let mut f = Fingerprint::default();
            f.os = os.into();
            f.commands = outputs
                .iter()
                .map(|o| {
                    let mut l = FingerprintLine::default();
                    l.command = "tool --version".into();
                    l.output = (*o).into();
                    l
                })
                .collect();
            f
        };
        assert!(!fingerprint_failed(&of("Windows 11", &[])));
        assert!(!fingerprint_failed(&of(
            "Windows 11",
            &["tool 1.2", "exit code is 0", "exited: fine"]
        )));
        assert!(fingerprint_failed(&of("", &[])));
        for failed in [
            "not found on the proof PATH",
            "timed out",
            "cannot start: access denied",
            "killed: half a line",
            "killed:",
            "exit 3: usage",
            "exit 3:",
            "exit -1073741819: crashed",
        ] {
            assert!(fingerprint_failed(&of("Windows 11", &["tool 1.2", failed])), "{failed}");
        }
        // The newest receipt that counts skips one measured under such a fingerprint, and so does `measured_under`.
        let mut whole = receipt("s1", "L1", "I1");
        whole.fingerprint = of("Windows 11", &["tool 1.2"]);
        let mut broken = receipt("s2", "L1", "I1");
        broken.fingerprint = of("Windows 11", &["timed out"]);
        let r = Receipts::index(&[line(&whole), line(&broken)], &[record(&whole), record(&broken)]);
        assert_eq!(r.newest().map(|x| x.step.as_str()), Some("s1"));
        assert!(r.measured_under("A1-S1", &fingerprint_digest(&whole.fingerprint)));
        assert!(!r.measured_under("A1-S1", &fingerprint_digest(&broken.fingerprint)));
        assert!(!r.measured_under("A2-S1", &fingerprint_digest(&whole.fingerprint)));
    }
}
