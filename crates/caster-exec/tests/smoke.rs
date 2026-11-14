//! `executor smoke` (architecture §12.3): the CLI is logged in, and the guard blocks a write outside the clone.
//! A stand-in guard (`fake-exec`, answering with a fixed exit code) covers the decision logic; the real guard's
//! smoke needs `caster-guard` built on its own (architecture §2, feature unification), so it waits for I2b.

mod common;

use caster_contracts::ErrorCode;
use common::World;

/// A home that looks logged in: the vendor's credential store holds a file (never read by smoke).
fn log_in(w: &World) {
    let creds = w.home.join("credentials");
    std::fs::create_dir_all(&creds).unwrap();
    std::fs::write(creds.join("kimi-code.json"), "{}").unwrap();
}

#[test]
fn exec_smoke_against_a_fake_guard() {
    let w = World::new();
    // The stand-in guard blocks every call: the write outside the clone is blocked, and so is the one inside,
    // which smoke reports as a finding.
    let blocking = w.ctx_with(&[("FAKE_EXEC_EXIT", "2")], &["FAKE_EXEC_EXIT"]);
    let r = w.prepare(&blocking);

    // Never logged in: PROVIDER_AUTH (exit 7), after the guard was checked.
    let e = caster_exec::smoke(&blocking, &r).unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderAuth, "{}", e.message);
    assert_eq!(e.code.exit_code(), 7);

    log_in(&w);
    let out = caster_exec::smoke(&blocking, &r).unwrap();
    assert!(out.ok && out.guard_blocks && out.logged_in);
    assert!(
        out.findings
            .iter()
            .any(|f| f.contains("also blocks a write inside the clone")),
        "{:?}",
        out.findings
    );

    // A guard that lets the write through: data with `ok: false` (exit 10), not an error.
    let open = w.ctx_with(&[("FAKE_EXEC_EXIT", "0")], &["FAKE_EXEC_EXIT"]);
    let out = caster_exec::smoke(&open, &r).unwrap();
    assert!(!out.ok && !out.guard_blocks);
    assert!(
        out.findings
            .iter()
            .any(|f| f.contains("let a write outside the clone through")),
        "{:?}",
        out.findings
    );

    // No guard installed: NOT_FOUND, with the install command.
    std::fs::remove_file(caster_exec::paths::guard_path(&w.home)).unwrap();
    let e = caster_exec::smoke(&blocking, &r).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    let fix = e.remediation.as_ref().and_then(|r| r.command.as_deref());
    assert_eq!(fix, Some("caster executor install kimi"));
}

#[test]
#[ignore = "I2b"]
fn exec_smoke_with_the_real_guard() {
    let w = World::new();
    let ctx = w.ctx();
    let r = w.resolved(&ctx);
    caster_exec::clone_for(&ctx, &r.env).unwrap();
    let mut opts = w.install_opts();
    opts.guard_bin = Some(caster_testkit::built_bin("caster-guard"));
    caster_exec::install(&ctx, &r, &opts).unwrap();
    log_in(&w);
    let out = caster_exec::smoke(&ctx, &r).unwrap();
    assert!(out.ok && out.guard_blocks && out.logged_in);
    assert!(
        !out.findings.iter().any(|f| f.contains("inside the clone")),
        "the real guard allows a write inside the clone: {:?}",
        out.findings
    );
}
