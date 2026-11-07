//! caster-merge: review, merge and push (architecture §7.11, §8.3).
//!
//! It reaches the gate and the acceptance lines only through `ctx.providers.gate`, so it never depends on
//! caster-flow; its tests use `caster_op::fakes::FakeGate`. The ops' signatures are frozen by the bootstrap;
//! slice A6 implements the bodies (build plan §1.2).

mod ops;

pub use ops::*;
