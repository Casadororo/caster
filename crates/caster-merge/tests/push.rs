//! `push` refusals (R-GIT-01, build plan §1.10 `push_refuses_*`): each check of architecture §8.3 alone.

mod common;

use caster_contracts::ErrorCode;
use caster_merge::push::{PrivateOriginEntry, store_private};
use caster_op::fakes::{FixedClock, epoch};
use caster_testkit::FixtureRepo;
use common::*;
use std::sync::Arc;

/// A repository whose integration branch is one commit ahead of the origin, with a gate pass for HEAD.
fn ahead(cfg: &str) -> World {
    let repo = FixtureRepo::new("main")
        .config(cfg)
        .push()
        .commit("Owner 2026-01-01: local work", &[("Caster-Stage", "owner")]);
    let w = World::new(repo);
    w.seed_gate_pass();
    w
}

fn origin_main(w: &World) -> String {
    w.repo
        .git(&["--git-dir", w.repo.origin().to_str().unwrap(), "rev-parse", "main"])
}

#[test]
fn push_refuses_not_fast_forward() {
    let w = ahead(&public_config());
    // The origin gets a commit the local branch does not have.
    let base = w.repo.sha("HEAD~1");
    let tree = w.repo.git(&["rev-parse", "HEAD~1^{tree}"]);
    let other = w.repo.git(&["commit-tree", &tree, "-p", &base, "-m", "remote only"]);
    w.repo
        .git(&["push", "-q", "origin", &format!("{other}:refs/heads/main")]);
    let e = w.push().unwrap_err();
    assert_eq!((e.code, e.code.exit_code()), (ErrorCode::NotFastForward, 5));
    assert_eq!(origin_main(&w), other, "nothing was forced");
    assert!(w.ledger().is_empty());
}

#[test]
fn push_refuses_remote_url_mismatch() {
    let w = ahead(&config(
        "require_private = false\nremote_url = '^https://github\\.com/acme/'",
        "",
    ));
    let e = w.push().unwrap_err();
    assert_eq!((e.code, e.code.exit_code()), (ErrorCode::PushRemote, 3));
    assert!(!e.message.contains(&w.origin_url()), "the URL is not printed");
}

#[test]
fn push_refuses_a_branch_outside_push_refs_and_a_missing_remote() {
    let w = ahead(&config("require_private = false\npush_refs = [\"release/*\"]", ""));
    assert_eq!(code(w.push()), ErrorCode::PushRemote);
    let w = ahead(&config("require_private = false\nremote = \"upstream\"", ""));
    assert_eq!(code(w.push()), ErrorCode::PushRemote);
}

#[test]
fn push_refuses_not_private_when_never_verified() {
    let w = ahead(&config("require_private = \"verify\"", ""));
    let e = w.push().unwrap_err();
    assert_eq!((e.code, e.code.exit_code()), (ErrorCode::NotPrivate, 3));
    assert!(e.message.contains("attest"), "{}", e.message);
}

#[test]
fn push_refuses_not_private_after_the_url_changes_or_the_check_expires() {
    let w = ahead(&config("require_private = \"verify\"", ""));
    let url = w.origin_url();
    let mut entry = PrivateOriginEntry::default();
    entry.url = url.clone();
    entry.private = true;
    entry.visibility = "PRIVATE".into();
    entry.via = "gh".into();
    entry.checked_at = epoch();
    store_private(&w.ops, &url, entry).unwrap();
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let planned = w.push_with(&ctx).unwrap();
    assert_eq!((planned.private.via.as_str(), planned.pushed), ("cache", false));
    assert_eq!(origin_main(&w), w.repo.sha("HEAD~1"), "--plan pushes nothing");

    // 25 hours later the cached answer no longer counts.
    let mut late = w.ctx();
    late.clock = Arc::new(FixedClock::new(epoch() + chrono::Duration::hours(25)));
    assert_eq!(code(w.push_with(&late)), ErrorCode::NotPrivate);

    // A changed URL misses the cache.
    let elsewhere = w.repo.scratch().join("elsewhere.git");
    w.repo
        .git(&["remote", "set-url", "origin", elsewhere.to_str().unwrap()]);
    assert_eq!(code(w.push()), ErrorCode::NotPrivate);
    w.repo.git(&["remote", "set-url", "origin", &url]);
    let pushed = w.push().unwrap();
    assert!(pushed.pushed);
    assert_eq!(pushed.private.mode, "verify");
}

#[test]
fn push_refuses_not_private_without_an_attestation() {
    let w = ahead(&config("require_private = \"attest\"", ""));
    let e = w.push().unwrap_err();
    assert_eq!(e.code, ErrorCode::NotPrivate);
    assert_eq!(
        e.remediation.unwrap().command.as_deref(),
        Some("caster attest-private --remote origin")
    );
    // An attestation of another URL does not count; one of this URL does.
    w.attest_private("https://github.com/acme/other.git");
    assert_eq!(code(w.push()), ErrorCode::NotPrivate);
    let url = w.origin_url();
    w.attest_private(&url);
    let pushed = w.push().unwrap();
    assert_eq!(
        (pushed.private.via.as_str(), pushed.private.private),
        ("owner act", true)
    );
    // The attestation names that URL only: after a change the push needs a new one.
    let w2 = ahead(&config("require_private = \"attest\"", ""));
    w2.attest_private(&w2.origin_url());
    let moved = w2.repo.scratch().join("moved.git");
    w2.repo.git(&["remote", "set-url", "origin", moved.to_str().unwrap()]);
    assert_eq!(code(w2.push()), ErrorCode::NotPrivate);
}

#[test]
fn push_refuses_gate_missing() {
    let repo = FixtureRepo::new("main")
        .config(&public_config())
        .push()
        .commit("Owner 2026-01-01: local work", &[("Caster-Stage", "owner")]);
    let w = World::new(repo);
    let e = w.push().unwrap_err();
    assert_eq!((e.code, e.code.exit_code()), (ErrorCode::GateMissing, 5));
    // A pass for another tree does not count.
    w.seed_gate_pass();
    let repo = w.repo.commit("Owner 2026-01-01: more", &[("Caster-Stage", "owner")]);
    let w = World { repo, ..w };
    w.repo.write("x.txt", "x\n");
    w.repo.git(&["add", "x.txt"]);
    let repo = w.repo.commit("Owner 2026-01-01: a file", &[]);
    let w = World { repo, ..w };
    assert_eq!(code(w.push()), ErrorCode::GateMissing);
}

#[test]
fn push_refuses_subagent_caller() {
    let w = ahead(&public_config());
    for role in ["lane", "merger", "reviewer", "fixer", "subagent", "executor", "typo"] {
        let e = w.push_with(&w.ctx_with(&[("CASTER_ROLE", role)])).unwrap_err();
        assert_eq!(e.code, ErrorCode::PushRemote, "{role}");
    }
    // From a lane's linked worktree.
    let wt = w.repo.scratch().join("lane-wt");
    w.repo
        .git(&["worktree", "add", "-q", "-b", "worktree-agent-x", wt.to_str().unwrap()]);
    let mut ctx = w.ctx();
    ctx.cwd = wt.clone();
    let e = w.push_with(&ctx).unwrap_err();
    assert_eq!(e.code, ErrorCode::PushRemote);
    assert!(e.message.contains("linked worktree"), "{}", e.message);
    assert_eq!(origin_main(&w), w.repo.sha("HEAD~1"));
    // The orchestrator, from the main checkout, pushes.
    let pushed = w.push_with(&w.ctx_with(&[("CASTER_ROLE", "orchestrator")])).unwrap();
    assert!(pushed.pushed);
    assert_eq!(origin_main(&w), w.repo.head());
}

#[test]
fn push_plans_for_the_non_agent_roles_and_a_blank_role() {
    let w = ahead(&public_config());
    let mut reg = caster_op::Registry::new();
    caster_merge::register(&mut reg);
    for role in ["orchestrator", "owner", "interactive", " "] {
        let mut ctx = w.ctx_with(&[("CASTER_ROLE", role)]);
        ctx.opts.plan = true;
        let planned = reg.run_json(&ctx, "push", serde_json::json!({})).unwrap();
        assert_eq!(planned.json["pushed"], false, "{role}");
    }
}

#[test]
fn push_refuses_through_the_registry_without_network() {
    let w = ahead(&public_config());
    let mut reg = caster_op::Registry::new();
    caster_merge::register(&mut reg);
    let mut ctx = w.ctx();
    ctx.caps.network = false;
    let e = reg.run_json(&ctx, "push", serde_json::json!({})).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityDenied);
    ctx.caps.network = true;
    ctx.opts.plan = true;
    let planned = reg.run_json(&ctx, "push", serde_json::json!({})).unwrap();
    assert_eq!(planned.json["pushed"], false);
    assert!(
        planned.text.starts_with("would push main to origin"),
        "{}",
        planned.text
    );
}
