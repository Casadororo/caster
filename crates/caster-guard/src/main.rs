//! caster-guard: the executor policy guard (architecture §7.6, §12.2).
//!
//! - `caster-guard check --policy <file> [--format toolcall|argv]`: exit 0 allows; exit 2 blocks with a neutral
//!   message on stderr. It fails closed: an unreadable policy, unparsable input or a panic blocks.
//! - `caster-guard explain --policy <file> -- <command>`: the matched rule kind, in neutral words.
//!
//! It links caster-policy without its `primary` feature. Slice A8 writes it (build plan §1.2).

fn main() {
    todo!("A8")
}
