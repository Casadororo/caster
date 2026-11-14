//! The digest `gate.log` is keyed by: the gate (caster-flow), the hook `gate install` writes (caster-flow), push
//! (caster-merge) and `init` (caster-adopt) all derive it from `GateVerify::command()`, so they cannot drift apart.

use caster_contracts::config::GateVerify;
use caster_io::gatelog::verify_digest;

#[test]
fn gate_digest_is_the_same_in_flow_merge_and_adopt() {
    let steps = GateVerify::Steps(vec!["cargo build".into(), "".into(), "cargo test".into()]);
    for v in [
        GateVerify::Command("make test".into()),
        steps,
        GateVerify::Steps(vec!["one".into()]),
    ] {
        let canonical = v.command();
        assert_eq!(caster_flow::verify_command(&v), canonical);
        assert_eq!(caster_merge::verify_command(&v), canonical);
        assert_eq!(caster_adopt::verify_command(&v), canonical);
        assert_eq!(
            verify_digest(&caster_flow::verify_command(&v)),
            verify_digest(&caster_merge::verify_command(&v)),
        );
    }
    assert_eq!(
        GateVerify::Steps(vec!["cargo build".into(), "".into(), "cargo test".into()]).command(),
        "cargo build && cargo test"
    );
}
