//! caster-io: the process runner, git access, transactions and JSON settings merge, the ledger, the gate log and
//! the quota cache (architecture §7.4, §5, §6.5, §6.6).
//!
//! The signatures are frozen by the bootstrap; slice F2 implements the bodies (build plan §1.2).

pub mod fsx;
pub mod gatelog;
pub mod gitx;
pub mod ledger;
pub mod opsfs;
pub mod proc;
pub mod quota_cache;
