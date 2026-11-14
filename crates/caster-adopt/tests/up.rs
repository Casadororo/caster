//! `caster up` against `FakeLauncher`: the one-time token, the session's environment and the prompt nonce
//! (architecture §8.3).

mod common;

use caster_adopt::{ORCHESTRATE_PROMPT, UP_TOKEN_FILE, UpOp, UpToken};
use caster_contracts::ErrorCode;
use caster_contracts::input::{PresetArg, UpInput};
use caster_op::fakes::FakeLauncher;
use caster_op::{Capabilities, Op, Registry};
use chrono::Duration;
use common::World;
use serde_json::json;
use std::sync::Arc;

#[test]
fn adopt_up_writes_the_token_and_launches_with_it() {
    let w = World::new();
    w.init(PresetArg::Rust);
    let ctx = w.ctx();
    let mut input = UpInput::default();
    input.name = Some("acme".into());
    let out = UpOp::run(&ctx, input).unwrap().0;
    assert_eq!(out.session.short_id, "job0001");
    assert_eq!(out.session.name.as_deref(), Some("acme"));
    let now = ctx.now();
    assert_eq!(out.token_expires, Some(now + Duration::minutes(10)));

    let token: UpToken =
        serde_json::from_slice(&std::fs::read(w.ops_root.join("work").join(UP_TOKEN_FILE)).unwrap()).unwrap();
    assert_eq!(token.nonce.len(), 32);
    assert_eq!(token.created, Some(now));
    assert_eq!(token.expires, Some(now + Duration::minutes(10)));

    let reqs = w.launcher.requests();
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert_eq!(
        req.prompt,
        format!("{ORCHESTRATE_PROMPT} {}", token.nonce),
        "the nonce rides in the prompt"
    );
    assert_eq!(req.env.get("CASTER_UP_TOKEN"), Some(&token.nonce));
    assert_eq!(req.env.get("CASTER_ROLE").map(String::as_str), Some("orchestrator"));
    assert_eq!(req.env.len(), 2, "nothing else is put in the session's environment");
    assert!(caster_op::same_path(std::path::Path::new(&req.cwd), w.root()));
    assert_eq!(req.name.as_deref(), Some("acme"));

    // The output never carries the nonce.
    let text = serde_json::to_string(&out).unwrap();
    assert!(!text.contains(&token.nonce));

    // A second up replaces the token.
    UpOp::run(&ctx, UpInput::default()).unwrap();
    let second: UpToken =
        serde_json::from_slice(&std::fs::read(w.ops_root.join("work").join(UP_TOKEN_FILE)).unwrap()).unwrap();
    assert_ne!(second.nonce, token.nonce);
}

#[test]
fn adopt_up_is_an_owner_act_and_leaves_no_token_on_failure() {
    let w = World::new();
    w.init(PresetArg::Rust);
    let mut r = Registry::new();
    caster_adopt::register(&mut r);

    // An agent (no terminal, agent markers) is refused by the wrapper before anything runs.
    let e = r.run_json(&w.ctx(), "up", json!({})).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert!(w.launcher.requests().is_empty());
    assert!(!w.ops_root.join("work").join(UP_TOKEN_FILE).exists());

    // The owner on a terminal: through the wrapper, it launches.
    let mut ctx = w.ctx();
    ctx.caps = Capabilities::all();
    let rendered = r.run_json(&ctx, "up", json!({"name": "main"})).unwrap();
    assert!(
        rendered.text.contains("orchestrator started: job0001"),
        "{}",
        rendered.text
    );

    // Plan mode writes no token and starts nothing.
    let w2 = World::new();
    w2.init(PresetArg::Rust);
    let mut ctx = w2.ctx();
    ctx.caps = Capabilities::all();
    ctx.opts.plan = true;
    r.run_json(&ctx, "up", json!({})).unwrap();
    assert!(w2.launcher.requests().is_empty());
    assert!(!w2.ops_root.join("work").join(UP_TOKEN_FILE).exists());

    // A failed launch removes the token it wrote.
    let w3 = World::new();
    w3.init(PresetArg::Rust);
    let mut ctx = w3.ctx();
    let mut failing = FakeLauncher::new();
    failing.error = Some(caster_contracts::CasterError::new(
        ErrorCode::ProviderUnavailable,
        "request failed: error",
    ));
    let failing = Arc::new(failing);
    ctx.providers.launcher = failing.clone();
    let e = UpOp::run(&ctx, UpInput::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderUnavailable);
    assert_eq!(failing.requests().len(), 1);
    assert!(!w3.ops_root.join("work").join(UP_TOKEN_FILE).exists());

    // Outside a project there is nothing to start.
    let w4 = World::new();
    assert_eq!(
        UpOp::run(&w4.ctx(), UpInput::default()).unwrap_err().code,
        ErrorCode::ConfigMissing
    );
}
