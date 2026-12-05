//! caster-io: the process runner, git access, transactions and JSON settings merge, the ledger, the gate log, the
//! quota cache (architecture §7.4, §5, §6.5, §6.6), the proof receipts that count (docs/design/specialists.md
//! §7.3), whether a proof job runs now (§7.9) and the listing of a reviewer's evidence copy (§7.4).
//!
//! Every function returns `CasterError` with a fixed message plus non-secret values (architecture §6.2): git's
//! own messages are reduced to one line and stripped of URL credentials before they reach an error.

mod err;
pub mod fsx;
pub mod gatelog;
pub mod gitx;
pub mod ledger;
pub mod opsfs;
pub mod proc;
pub mod proofjob;
pub mod quota_cache;
pub mod receipts;
pub mod staged;
pub mod text;
