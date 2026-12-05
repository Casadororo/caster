//! The proof receipts that count (docs/design/specialists.md §7.3, §7.9, R-SPEC-03): one reading of the ledger's
//! `proof.ran` lines for every reader, so `next`, the engine, the merge's `PROOF_MISSING` and `PROOF_STALE`, and the
//! ratchet's noise floors never disagree on which receipt stands.
//!
//! Lane code can append a line to the ledger (§7.9), so a `proof.ran` line counts only when its `step` names a done
//! proof step record of the same slice that measured the same lane head and integration head and holds the line's
//! digest ([`Receipts::index`], [`receipt_digest`]): a line appended under a real step's name with other content, a
//! newer `passed` among them, counts for nothing. The step records are writable by lane code too: the check raises
//! the bar, it does not close it.
//!
//! It lives here, under the tier-3 crates, because `caster-state` (`next`, the engine's view) and `caster-merge` (the
//! merge gate) may not depend on each other.

use crate::gitx::Git;
use caster_contracts::CasterError;
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::ledger::{Event, LedgerLine};
use caster_contracts::proof::Receipt;
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;

/// The digest a proof step record keeps of the receipt it recorded (`StepProof::receipt`): the SHA-256 of the
/// receipt's JSON as the ledger holds it, so the engine's line and a reader's parse of it give the same digest.
pub fn receipt_digest(r: &Receipt) -> String {
    crate::fsx::sha256_hex(&serde_json::to_vec(r).unwrap_or_default())
}

/// The receipts that count ([`Receipts::index`]), by slice and lane head, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Receipts(BTreeMap<(String, String), Vec<Counted>>);

/// One receipt that counts, with the place of its line in the ledger read and the time it was recorded.
#[derive(Debug, Clone, PartialEq)]
struct Counted {
    n: usize,
    ts: DateTime<Utc>,
    receipt: Receipt,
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
        let mut out: BTreeMap<(String, String), Vec<Counted>> = BTreeMap::new();
        for (n, line) in ledger.iter().enumerate() {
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
                    .push(Counted {
                        n,
                        ts: line.ts,
                        receipt: r.clone(),
                    });
            }
        }
        Self(out)
    }

    /// The newest receipt of `slice` at `lane_head` measured on `integration`.
    pub fn for_pair(&self, slice: &str, lane_head: &str, integration: &str) -> Option<&Receipt> {
        self.0.get(&(slice.to_string(), lane_head.to_string())).and_then(|v| {
            v.iter()
                .rev()
                .map(|c| &c.receipt)
                .find(|r| r.integration == integration)
        })
    }

    /// The newest receipt of `slice` at `lane_head`, on any integration head.
    pub fn latest(&self, slice: &str, lane_head: &str) -> Option<&Receipt> {
        self.0
            .get(&(slice.to_string(), lane_head.to_string()))
            .and_then(|v| v.last())
            .map(|c| &c.receipt)
    }

    /// Every receipt that counts, by slice and lane head, oldest first within each.
    pub fn all(&self) -> impl Iterator<Item = &Receipt> {
        self.0.values().flatten().map(|c| &c.receipt)
    }

    /// Every receipt of `slice` that counts, on any lane head, newest first (the reverse of the ledger's order), each
    /// with the time its line was recorded: what `caster proof show` lists.
    pub fn of_slice(&self, slice: &str) -> Vec<(DateTime<Utc>, &Receipt)> {
        let mut v: Vec<&Counted> = self
            .0
            .iter()
            .filter(|((s, _), _)| s == slice)
            .flat_map(|(_, c)| c)
            .collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.n));
        v.into_iter().map(|c| (c.ts, &c.receipt)).collect()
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
}
