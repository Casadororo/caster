//! caster-adopt: init, setup, uninstall, rollback and up (architecture §7.12, §16).
//!
//! It reaches Claude Code only through `ctx.providers.plugins` and `ctx.providers.launcher`. The ops' signatures
//! are frozen by the bootstrap; slice A5 implements the bodies (build plan §1.2).

mod ops;

pub use ops::*;
