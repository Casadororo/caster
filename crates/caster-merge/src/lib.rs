//! caster-merge: review, merge and push (architecture §7.11, §8.3).
//!
//! - [`review`]: review packets (claims only, with the prompt hash the Agent hook checks), records, decisions,
//!   checks and digests, kept in `<ops>/reviews/`.
//! - [`merge`]: `merge plan`, `stage`, `finish` and `abort`, one slice at a time under the merge lock
//!   `<ops>/merge.lock.json`; and the engine's own commits, through the same commit path and lock
//!   ([`merge::engine_commit`]).
//! - `proof`: the merge's exam check, `EXAM_INVALID`: a changed exam parses and lints clean against the integration
//!   head's config (R-PROOF-02); and the proof gate, `PROOF_MISSING` and `PROOF_STALE`: the runs the integration head
//!   selects need a passing receipt that stands for the lane head (R-SPEC-03); an exam at the integration head that
//!   cannot be used refuses the work it guards (`EXAM_INVALID`, SP14.c). [`exams_at`] and [`exams_read_at`] are its
//!   exam readers.
//! - `ratchet`: the static ratchet, `RATCHET`: a changed exam never weakens the integration head's, unless the
//!   owner's Allow for that commit names the item, the field and the value (R-PROOF-01).
//! - [`push`]: the only route to the remote, with every check of §8.3 and the private-origin cache
//!   `<ops>/private-origin.json`.
//!
//! It reaches the gate and the acceptance lines only through `ctx.providers.gate`, so it never depends on
//! caster-flow; its tests use `caster_op::fakes::FakeGate`. Enforcement reads the config committed on the
//! integration branch, never a lane's copy (§4.3). The ops' signatures are frozen by the bootstrap (build plan
//! §1.2).

mod lane;
pub mod merge;
mod ops;
mod proof;
pub mod push;
mod ratchet;
mod repo;
pub mod review;

pub use ops::*;
pub use proof::{exams_at, exams_read_at};
pub use repo::{GIT_REDIRECTS, verify_command};
