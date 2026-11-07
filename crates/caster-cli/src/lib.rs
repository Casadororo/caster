//! caster-cli: the CLI adapter generated from the registry (architecture §7.13, §6.1 to §6.3, §8.1): the clap
//! tree with the global flags, the envelope, exit codes, `--format jsonl|md`, `--timings` and completions.
//!
//! The signatures are frozen by the bootstrap; slice F8 implements the bodies (build plan §1.2).

use caster_contracts::{CasterError, Envelope, Meta};
use caster_op::{Ctx, GlobalOpts, OpEntry, Registry, Rendered};
use std::ffi::OsString;

/// The full command tree: every op's CLI path, the global flags, and the hidden `hook` and `mcp` commands that
/// the `caster` binary dispatches itself.
pub fn command(_reg: &Registry) -> clap::Command {
    todo!("F8")
}

/// Parses `argv`, builds the context with `make_ctx`, runs the op and prints the result; returns the exit code
/// (architecture §6.2). `--json` prints exactly one envelope, usage errors included.
pub fn run(_reg: &Registry, _argv: Vec<OsString>, _make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>) -> u8 {
    todo!("F8")
}

/// The envelope of an op's result.
pub fn envelope(_op: &OpEntry, _r: Result<Rendered, CasterError>, _meta: Meta) -> Envelope {
    todo!("F8")
}

/// The completion script of a shell.
pub fn completions(_reg: &Registry, _shell: clap_complete::Shell) -> String {
    todo!("F8")
}
