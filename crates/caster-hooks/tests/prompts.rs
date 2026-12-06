//! UserPromptSubmit and SessionStart (architecture §10.4, §10.5): owner acts with provenance and every refusal
//! path, engine-step registration, the agent-shell marker, the version handshake and legacy orchestrator cards.

mod common;

use caster_contracts::config::ProjectConfig;
use caster_contracts::hook::{BlockDecision, HookEvent};
use caster_contracts::ledger::{
    ActKind, Event, LedgerLine, MergeRefused, MergedEvent, OwnerAct, Provenance, Role, RoleVia, SessionRole, Source,
};
use caster_contracts::state::{ActionDo, ActionKind, NextAction, Stage};
use caster_io::opsfs;
use caster_op::fakes;
use common::*;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn prompt(w: &World, who: &Who, text: &str) -> String {
    let out = w.run(HookEvent::UserPrompt, who, json!({"prompt": text}));
    assert!(out.decision.is_none(), "a prompt is never blocked: {out:?}");
    context(&out)
}

fn owner_acts(w: &World) -> Vec<OwnerAct> {
    w.ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::OwnerAct(a) => Some(a),
            _ => None,
        })
        .collect()
}

fn role_of(w: &World, session: &str) -> Role {
    let who = Who::session(session, w.root());
    let ctx = w.ctx_at(w.root(), &[]);
    caster_hooks::resolve_role(&ctx, &who.input(HookEvent::PreToolUse, json!({})))
}

#[test]
fn hook_owner_act_recorded_from_plain_owner_prompt() {
    let w = World::new();
    let owner = w.interactive();
    let c = prompt(&w, &owner, "hold: ci red");
    assert!(c.contains("Owner act recorded: hold (ci red)."), "{c}");
    assert!(c.contains("Work on hold since 14:02 UTC (ci red)."), "{c}");
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].act, ActKind::Hold);
    match &acts[0].provenance {
        Some(Provenance::UserPrompt(p)) => {
            assert_eq!(p.session_id, INTERACTIVE);
            assert_eq!(p.prompt_sha, caster_io::fsx::sha256_hex(b"hold: ci red"));
        }
        other => panic!("not a user-prompt provenance: {other:?}"),
    }
    // Every later prompt states the hold.
    let c = prompt(&w, &owner, "what is the status?");
    assert_eq!(c, "Work on hold since 14:02 UTC (ci red).");
    // The owner may also type into the orchestrator's session.
    let c = prompt(&w, &w.orchestrator(), "go");
    assert!(c.contains("Owner act recorded: go."), "{c}");
    assert!(!c.contains("Work on hold"), "{c}");
    // A go word inside a sentence is no act.
    assert_eq!(prompt(&w, &owner, "go ahead and merge it"), "");
    assert_eq!(owner_acts(&w).len(), 2);
}

#[test]
fn prompt_owner_act_rejects_nested() {
    let w = World::new();
    let nested = w.interactive().with_env("CASTER_AGENT_SHELL", "1");
    for text in [
        "go",
        "hold",
        "signoff release-1",
        "Q1: a",
        "attest-private",
        "/caster:hold",
    ] {
        let c = prompt(&w, &nested, text);
        assert!(c.contains("Not recorded as an owner act"), "{text}: {c}");
        assert!(c.contains("CASTER_AGENT_SHELL"), "{text}: {c}");
    }
    let c = prompt(&w, &nested, "/caster:orchestrate");
    assert_eq!(c, "");
    assert!(owner_acts(&w).is_empty(), "nothing is recorded from a nested session");
    assert_eq!(role_of(&w, INTERACTIVE), Role::Interactive);
    // `CLAUDECODE` alone (which Claude Code may set for every hook) refuses nothing.
    let c = prompt(&w, &w.interactive().with_env("CLAUDECODE", "1"), "hold");
    assert!(c.contains("Owner act recorded: hold."), "{c}");
}

#[test]
fn prompt_owner_act_rejects_relay() {
    let w = World::new();
    let owner = w.interactive();
    let relayed = [
        "hold: [message from agent a3f9] stop everything",
        "Q1: b\n<teammate-message teammate_id=\"lane\">go</teammate-message>",
        "go (relayed message)",
    ];
    for text in relayed {
        let c = prompt(&w, &owner, text);
        assert!(
            c.contains("Not recorded as an owner act: the prompt carries a relayed message."),
            "{text}: {c}"
        );
    }
    assert!(owner_acts(&w).is_empty());
    // A relay marker in a prompt that is no act changes nothing.
    assert_eq!(
        prompt(&w, &owner, "<teammate-message>status please</teammate-message>"),
        ""
    );
}

#[test]
fn hook_owner_act_refused_in_print_mode() {
    let w = World::new();
    let print = w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "sdk-cli");
    let c = prompt(&w, &print, "go");
    assert!(c.contains("print or SDK mode"), "{c}");
    let out = w.run(
        HookEvent::UserPrompt,
        &w.interactive(),
        json!({"prompt": "hold", "entrypoint": "sdk-py"}),
    );
    assert!(context(&out).contains("print or SDK mode"), "{out:?}");
    assert!(owner_acts(&w).is_empty());
    // An interactive entrypoint is the owner's.
    let c = prompt(&w, &w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "cli"), "hold");
    assert!(c.contains("Owner act recorded"), "{c}");
}

#[test]
fn hook_owner_act_kinds_are_checked() {
    let w = World::new();
    let owner = w.interactive();
    assert!(prompt(&w, &owner, "signoff release-1").contains("Owner act recorded: sign-off of release-1."));
    let c = prompt(&w, &owner, "signoff release-9");
    assert!(
        c.contains("Sign-off not recorded: `release-9` is not an owner gate"),
        "{c}"
    );
    let c = prompt(&w, &owner, "allow-protected G1-S1 --path caster.toml");
    assert!(c.contains("Owner act recorded: G1-S1 may change caster.toml."), "{c}");
    let c = prompt(&w, &owner, "allow-protected not-an-id");
    assert!(c.contains("allow-protected not recorded"), "{c}");
    let c = prompt(&w, &owner, "attest-private");
    assert!(
        c.contains("Owner act recorded: the remote") && c.contains("origin.git"),
        "{c}"
    );
    let kinds: Vec<ActKind> = owner_acts(&w).iter().map(|a| a.act).collect();
    assert_eq!(
        kinds,
        vec![ActKind::Signoff, ActKind::AllowProtected, ActKind::AttestPrivate]
    );
}

/// Specialists §8: the machine words typed alone make the `machine` act, recorded with the prompt's provenance and
/// replied with how many proof jobs the engine's queue for the machine lists by then (`state.json`); in pt-BR also
/// `libera a máquina`. A sentence that starts with one stays the model's.
#[test]
fn typed_machine_act_counts_the_jobs_queued_for_it() {
    let text = config("").replacen("id = \"fixture\"", "id = \"fixture\"\nowner_language = \"pt-BR\"", 1);
    let w = World::with_config(&text);
    let owner = w.interactive();
    let c = prompt(&w, &owner, "machine");
    assert!(
        c.contains("Owner act recorded: machine.")
            && c.contains("The engine lists no proof job queued for the machine now."),
        "{c}"
    );
    // Two jobs queued: one before the prompt's time, one after it (a clock the engine read later).
    let mut state = caster_contracts::engine::EngineState::default();
    for (slice, at) in [
        ("G1-S1", fakes::epoch() - chrono::Duration::minutes(5)),
        ("G1-S2", fakes::epoch() + chrono::Duration::minutes(5)),
    ] {
        let mut q = caster_contracts::engine::MachineWait::default();
        q.slice = slice.into();
        q.since = Some(at);
        state.machine.push(q);
    }
    opsfs::write_json(&w.ops.join("engine").join("state.json"), &state).unwrap();
    let c = prompt(&w, &owner, "Libera a máquina!");
    assert!(
        c.contains("The engine lists 1 proof job queued for the machine."),
        "{c}"
    );
    assert_eq!(prompt(&w, &owner, "libera a máquina para o G1-S2"), "");
    let acts = owner_acts(&w);
    assert_eq!(
        acts.iter().map(|a| (a.act, a.reason.clone())).collect::<Vec<_>>(),
        [(ActKind::Machine, None), (ActKind::Machine, None)]
    );
    assert!(matches!(acts[1].provenance, Some(Provenance::UserPrompt(_))));
}

#[test]
fn hook_owner_answer_passes_the_secret_lint() {
    let w = World::with_config(&config(""));
    let questions = "## A. Blocks the milestone\n\n### 1. Retry policy\n**Question:** Retry?  **Context:** flaky CI  \
                     **Options:** (a) yes; (b) no\n**Default:** a   **Blocks:** G1-S1   **Source:** docs/x.md ~1\n\
                     **Answer:**\n";
    std::fs::write(w.ops.join("questions.md"), questions).unwrap();
    let owner = w.interactive();
    let token = format!("{}_{}", "ghp", "Ab3".repeat(12));
    let c = prompt(&w, &owner, &format!("Q1: use {token}"));
    assert!(
        c.contains("answer not recorded: it matches the github token pattern"),
        "{c}"
    );
    assert!(!c.contains(&token), "the matched value is never echoed: {c}");
    assert!(owner_acts(&w).is_empty());
    assert!(
        !std::fs::read_to_string(w.ops.join("questions.md"))
            .unwrap()
            .contains("ghp")
    );
    // A clean answer is written into the questions file and recorded.
    let c = prompt(&w, &owner, "Q1: b, retries hide real failures");
    assert!(c.contains("Owner act recorded: answer to Q1."), "{c}");
    let text = std::fs::read_to_string(w.ops.join("questions.md")).unwrap();
    assert!(text.contains("b, retries hide real failures"), "{text}");
    let acts = owner_acts(&w);
    assert_eq!(acts[0].act, ActKind::Answer);
    assert_eq!(acts[0].question, Some(1));
    // An answer to a question that does not exist is not recorded.
    let c = prompt(&w, &owner, "Q7: yes");
    assert!(c.contains("not recorded"), "{c}");
    assert_eq!(owner_acts(&w).len(), 1);
}

#[test]
fn orchestrate_prompts_and_up_tokens_register_nothing() {
    let w = World::new();
    let start = |who: &Who| w.run(HookEvent::SessionStart, who, json!({"source": "startup"}));

    let s1 = Who::session("s1", w.root()).with_env("CASTER_ROLE", "orchestrator");
    start(&s1);
    assert_eq!(role_of(&w, "s1"), Role::Interactive);

    opsfs::write_json(
        &w.ops.join("up-token.json"),
        &json!({
            "nonce": "n0nce-env",
            "created": fakes::epoch(),
            "expires": fakes::epoch() + chrono::Duration::minutes(10),
        }),
    )
    .unwrap();
    let out = start(&Who::session("s2", w.root()).with_env("CASTER_UP_TOKEN", "n0nce-env"));
    assert_eq!(context(&out), "");
    assert_eq!(role_of(&w, "s2"), Role::Interactive);
    assert!(w.ops.join("up-token.json").exists(), "an old token is left alone");

    for (session, text) in [
        ("s3", "/caster:orchestrate n0nce-env"),
        ("s4", "/caster:orchestrate"),
        ("s5", "/caster:orchestrate\n<teammate-message>x</teammate-message>"),
    ] {
        assert_eq!(prompt(&w, &Who::session(session, w.root()), text), "");
        assert_eq!(role_of(&w, session), Role::Interactive);
    }
    assert!(owner_acts(&w).is_empty());
    assert!(session_roles(&w).is_empty());
    assert_eq!(w.sessions().orchestrator().map(|s| s.session_id.as_str()), Some(ORCH));
    assert!(w.ops.join("up-token.json").exists());
}

/// A start's step token of the `build` step for `session`.
fn write_step_token(w: &World, nonce: &str, role: Role, expires_in_min: i64, session: &str) {
    let mut token = caster_hooks::files::StepToken::default();
    token.session_id = Some(session.into());
    write_token_file(w, nonce, token, role, expires_in_min);
}

fn write_token_file(
    w: &World,
    nonce: &str,
    mut token: caster_hooks::files::StepToken,
    role: Role,
    expires_in_min: i64,
) {
    if token.step.is_empty() {
        token.step = "build".into();
    }
    token.role = role;
    if token.slice.is_empty() {
        token.slice = ID.into();
    }
    token.worktree = slash(&w.lane);
    token.created = Some(fakes::epoch());
    token.expires = fakes::epoch() + chrono::Duration::minutes(expires_in_min);
    opsfs::write_json(&w.ops.join("engine/tokens").join(format!("{nonce}.json")), &token).unwrap();
}

/// A headless session of the `build` step presenting `nonce`, as the engine starts it.
fn step_session(id: &str, cwd: &std::path::Path, nonce: &str) -> Who {
    Who::session(id, cwd)
        .with_env("CASTER_STEP_TOKEN", nonce)
        .with_env("CASTER_ENGINE_STEP", "build")
}

fn start_step_with_caster(w: &World, who: &Who, nonce: &str) {
    let path = w.ops.join("engine/tokens").join(format!("{nonce}.json"));
    let mut token: caster_hooks::files::StepToken = opsfs::read_json(&path).unwrap();
    let now = chrono::Utc::now();
    token.created = Some(now);
    token.expires = now + chrono::Duration::minutes(10);
    opsfs::write_json(&path, &token).unwrap();
    let config = w.scratch().join("user.toml");
    std::fs::write(
        &config,
        format!("schema = 1\n[ops]\nroot = \"{}\"\n", slash(&w.scratch().join("ops"))),
    )
    .unwrap();
    let input = who.input(HookEvent::SessionStart, json!({"source": "startup"}));
    let mut child = Command::new(caster_testkit::built_bin("caster"))
        .args(["hook", "session-start"])
        .current_dir(&who.cwd)
        .env_clear()
        .envs(caster_testkit::system_env())
        .envs(w.repo.git_env().vars().to_vec())
        .env("CASTER_CONFIG", &config)
        .envs(who.env_refs())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&input).unwrap())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

fn session_roles(w: &World) -> Vec<SessionRole> {
    w.ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::SessionRole(r) => Some(r),
            _ => None,
        })
        .collect()
}

#[test]
fn step_token_registers_the_role_once() {
    let w = World::new();
    write_step_token(&w, "step-once", Role::Lane, 10, "headless-lane");
    let who = step_session("headless-lane", &w.lane, "step-once");
    start_step_with_caster(&w, &who, "step-once");
    let sessions = w.sessions();
    let entry = sessions.get("headless-lane").unwrap();
    assert_eq!(entry.role, Role::Lane);
    assert_eq!(entry.via, Some(RoleVia::StepToken));
    assert_eq!(entry.step.as_deref(), Some("build"));
    assert_eq!(entry.slice.as_deref(), Some(ID));
    assert_eq!(entry.worktree.as_deref(), Some(slash(&w.lane).as_str()));
    assert!(!w.ops.join("engine/tokens/step-once.json").exists());
    // The registration is recorded like the up token's.
    let roles = session_roles(&w);
    assert_eq!(roles.len(), 1, "{roles:?}");
    assert_eq!(
        (
            roles[0].session_id.as_str(),
            roles[0].role,
            roles[0].via,
            roles[0].step.as_deref(),
            roles[0].slice.as_deref()
        ),
        ("headless-lane", Role::Lane, RoleVia::StepToken, Some("build"), Some(ID))
    );

    let reused = step_session("headless-reused", &w.lane, "step-once");
    w.run(HookEvent::SessionStart, &reused, json!({"source": "startup"}));
    assert_eq!(role_of(&w, "headless-reused"), Role::Interactive);

    write_step_token(&w, "step-expired", Role::Reviewer, -1, "headless-expired");
    let expired = step_session("headless-expired", &w.lane, "step-expired");
    w.run(HookEvent::SessionStart, &expired, json!({"source": "startup"}));
    assert_eq!(role_of(&w, "headless-expired"), Role::Interactive);
    assert_eq!(session_roles(&w).len(), 1, "a refused token records nothing");
}

#[test]
fn step_token_registers_only_the_session_it_names() {
    let w = World::new();
    // A start's token presented by another session registers nothing, and is spent.
    write_step_token(&w, "step-for-picked", Role::Lane, 10, "picked-session");
    let other = step_session("other-session", &w.lane, "step-for-picked");
    w.run(HookEvent::SessionStart, &other, json!({"source": "startup"}));
    assert!(
        w.sessions()
            .get("other-session")
            .is_none_or(|s| s.registered_at.is_none())
    );
    assert!(!w.ops.join("engine/tokens/step-for-picked.json").exists());
    assert!(session_roles(&w).is_empty());
    let picked = step_session("picked-session", &w.lane, "step-for-picked");
    w.run(HookEvent::SessionStart, &picked, json!({"source": "startup"}));
    assert!(
        w.sessions()
            .get("picked-session")
            .is_none_or(|s| s.registered_at.is_none()),
        "the spent token registers nobody afterwards"
    );
}

/// A resume's token of `step` (the `build` step when empty), `role` and `slice` (the fixture's slice when empty),
/// naming the session it resumes.
fn write_resume_token(w: &World, nonce: &str, step: &str, role: Role, slice: &str, resume_of: &str) {
    let mut token = caster_hooks::files::StepToken::default();
    token.step = step.into();
    token.slice = slice.into();
    token.resume_of = Some(resume_of.into());
    write_token_file(w, nonce, token, role, 10);
}

/// The `build` step's lane session `headless-lane`, registered by its start's token.
fn start_lane_step(w: &World) {
    write_step_token(w, "step-start", Role::Lane, 10, "headless-lane");
    let who = step_session("headless-lane", &w.lane, "step-start");
    w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
    assert_eq!(w.sessions().get("headless-lane").unwrap().via, Some(RoleVia::StepToken));
}

/// Engine §7: MCP `ask_add` reaches an agent role only in an engine step's session, whose role its step token
/// registered: the lane and the reviewer of engine steps may ask; a subagent lane or reviewer of an interactive
/// session, and an engine step's session that no token registered, may not. The other tools keep their gating.
#[test]
fn ask_add_reaches_an_agent_role_only_in_an_engine_step() {
    let w = World::new();
    let ask = "mcp__plugin_caster_team__ask_add";
    let input = json!({"title": "Wording", "question": "Which greeting?", "default": "hello"});
    start_lane_step(&w);
    let lane_step = Who::session("headless-lane", &w.lane).with_env("CASTER_ENGINE_STEP", "build");
    assert_passed(&w.pre(&lane_step, ask, input.clone()));
    assert_denied(&w.pre(&lane_step, "mcp__plugin_caster_team__next", json!({})), "MCP");

    let mut token = caster_hooks::files::StepToken::default();
    token.step = "review".into();
    token.session_id = Some("headless-review".into());
    write_token_file(&w, "review-start", token, Role::Reviewer, 10);
    let review_step = Who::session("headless-review", &w.lane)
        .with_env("CASTER_STEP_TOKEN", "review-start")
        .with_env("CASTER_ENGINE_STEP", "review");
    w.run(HookEvent::SessionStart, &review_step, json!({"source": "startup"}));
    assert_eq!(
        w.sessions().get("headless-review").map(|e| e.role),
        Some(Role::Reviewer)
    );
    assert_passed(&w.pre(&review_step, ask, input.clone()));
    assert_denied(
        &w.pre(&review_step, "mcp__plugin_caster_team__status", json!({})),
        "R-REV-02",
    );

    // Outside an engine step: a subagent lane and a subagent reviewer are denied.
    assert_denied(&w.pre(&w.lane_agent(), ask, input.clone()), "MCP");
    assert_denied(&w.pre(&w.agent("reviewer", &w.lane), ask, input.clone()), "R-REV-02");
    // A session that names a step no token registered for it is confined, and denied.
    let forged = Who::session("forged", &w.lane).with_env("CASTER_ENGINE_STEP", "build");
    assert_denied(&w.pre(&forged, ask, input.clone()), "R-REV-02");
    // The orchestrator and the owner's session ask as before.
    assert_passed(&w.pre(&w.orchestrator(), ask, input.clone()));
    assert_passed(&w.pre(&w.interactive(), ask, input));
}

/// E3: the planner and the decider of engine steps, which their step tokens register, are confined as reviewers:
/// they write nothing (R-REV-01) and read no review, decision or ops file (R-REV-02); they read the code (the planner
/// in the main checkout, the decider in the lane's worktree, its cwd), and may ask the owner.
#[test]
fn engine_planner_and_decider_sessions_read_only_as_reviewers() {
    let w = World::new();
    let ask = "mcp__plugin_caster_team__ask_add";
    for (role, step, session, in_lane) in [
        (Role::Planner, "20261120-0001-plan", "headless-plan", false),
        (Role::Decider, "20261120-0002-decide-G1-S1", "headless-decide", true),
    ] {
        let cwd = if in_lane {
            w.lane.clone()
        } else {
            w.root().to_path_buf()
        };
        let at = |rel: &str| if in_lane { w.at_lane(rel) } else { w.at_root(rel) };
        let mut token = caster_hooks::files::StepToken::default();
        token.step = step.into();
        token.session_id = Some(session.into());
        write_token_file(&w, step, token, role, 10);
        let who = Who::session(session, &cwd)
            .with_env("CASTER_STEP_TOKEN", step)
            .with_env("CASTER_ENGINE_STEP", step);
        w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
        assert_eq!(w.sessions().get(session).map(|e| e.role), Some(role));
        let write = json!({"file_path": at("src/x.rs"), "content": "x"});
        assert_denied(&w.pre(&who, "Write", write), "R-REV-01");
        assert_denied(&w.bash(&who, "rm -rf src"), "R-REV-01");
        assert_denied(
            &w.pre(&who, "Read", json!({"file_path": at("docs/process/DECISIONS.md")})),
            "R-REV-02",
        );
        let ops_review = format!("{}/reviews/g1-s1.json", slash(&w.ops));
        assert_denied(&w.pre(&who, "Read", json!({"file_path": ops_review})), "R-REV-02");
        assert_passed(&w.pre(&who, "Read", json!({"file_path": at("caster.toml")})));
        let question = json!({"title": "Scope", "question": "Which milestone?", "default": "the first"});
        assert_passed(&w.pre(&who, ask, question));
    }
    // The plugin agents of the same names are confined the same way.
    for name in ["planner", "decider"] {
        let who = w.agent(name, w.root());
        assert_denied(&w.bash(&who, "rm -rf src"), "R-REV-01");
        assert_denied(&w.bash(&who, "cat docs/process/DECISIONS.md"), "R-REV-02");
    }
}

/// E3 (R-LANE-02, R-REV-01): no engine step records a review or decides a finding from its shell. The roles that
/// write (lane, fixer, brief writer) are denied by R-LANE-02, the read-only ones by their allowlist, or by R-OWN-01
/// when they unset the step's marker to do it (SEC.c2); the orchestrator still may.
#[test]
fn engine_step_sessions_never_record_reviews_or_decisions() {
    let w = World::new();
    for (role, step, session, rule) in [
        (Role::Fixer, "20261121-0001-fix-G1-S1", "headless-fix", "R-LANE-02"),
        (Role::Lane, "20261121-0002-build-G1-S1", "headless-build", "R-LANE-02"),
        (
            Role::BriefWriter,
            "20261121-0003-brief-G1-S1",
            "headless-brief",
            "R-LANE-02",
        ),
        (
            Role::Reviewer,
            "20261121-0004-review-G1-S1",
            "headless-review",
            "R-REV-01",
        ),
        (
            Role::Decider,
            "20261121-0005-decide-G1-S1",
            "headless-decide",
            "R-REV-01",
        ),
    ] {
        let mut token = caster_hooks::files::StepToken::default();
        token.step = step.into();
        token.session_id = Some(session.into());
        write_token_file(&w, step, token, role, 10);
        let who = Who::session(session, &w.lane)
            .with_env("CASTER_STEP_TOKEN", step)
            .with_env("CASTER_ENGINE_STEP", step);
        w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
        assert_eq!(w.sessions().get(session).map(|e| e.role), Some(role));
        for command in [
            format!("caster review record {ID} --file build/{ID}/review.json"),
            format!("caster review decide {ID} 1 fix --reason 'needed'"),
        ] {
            assert_denied(&w.bash(&who, &command), rule);
        }
        // SEC.c2: the step's marker removed to run caster is R-OWN-01's, after R-LANE-02's writes.
        let unset = if rule == "R-LANE-02" { rule } else { "R-OWN-01" };
        let command = format!("env -u CASTER_ENGINE_STEP caster review decide {ID} 1 no-change --reason x");
        assert_denied(&w.bash(&who, &command), unset);
    }
    let orch = w.orchestrator();
    assert_passed(&w.bash(&orch, &format!("caster review decide {ID} 1 fix --reason 'needed'")));
}

/// E3 (R-LANE-02): no engine step stages, finishes or aborts a merge from its shell, its variables unset or not:
/// the engine runs its merges itself. An engine step session no token registered is confined as the digest, and is
/// denied too. The 0.1 flow's merger subagent and the orchestrator still merge.
#[test]
fn engine_step_sessions_never_run_a_merge() {
    let w = World::new();
    let commands = [
        format!("caster merge finish {ID} --summary 'fixed'"),
        format!("caster merge stage {ID}"),
        format!("caster merge abort {ID}"),
        format!("env -u CASTER_ENGINE_STEP -u CASTER_STEP_TOKEN caster merge finish {ID} --summary x"),
    ];
    for (role, step, session) in [
        (Role::Fixer, "20261121-0011-fix-G1-S1", "headless-fix"),
        (Role::Lane, "20261121-0012-build-G1-S1", "headless-build"),
        (Role::BriefWriter, "20261121-0013-brief-G1-S1", "headless-brief"),
        (Role::Reviewer, "20261121-0014-review-G1-S1", "headless-review"),
        (Role::Planner, "20261121-0015-plan", "headless-plan"),
        (Role::Decider, "20261121-0016-decide-G1-S1", "headless-decide"),
    ] {
        let mut token = caster_hooks::files::StepToken::default();
        token.step = step.into();
        token.session_id = Some(session.into());
        write_token_file(&w, step, token, role, 10);
        let who = Who::session(session, &w.lane)
            .with_env("CASTER_STEP_TOKEN", step)
            .with_env("CASTER_ENGINE_STEP", step);
        w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
        assert_eq!(w.sessions().get(session).map(|e| e.role), Some(role));
        for command in &commands {
            assert_denied(&w.bash(&who, command), "R-LANE-02");
        }
    }
    let confined = Who::session("headless-unregistered", &w.lane).with_env("CASTER_ENGINE_STEP", "build");
    for command in &commands {
        assert_denied(&w.bash(&confined, command), "R-LANE-02");
    }
    for who in [w.agent("merger", w.root()), w.orchestrator()] {
        assert_passed(&w.bash(&who, &format!("caster merge stage {ID}")));
        assert_passed(&w.bash(&who, &format!("caster merge finish {ID} --summary 'merged'")));
    }
}

#[test]
fn a_resume_token_registers_the_resumed_session() {
    let w = World::new();
    start_lane_step(&w);
    // The resume's fresh token names the session it resumes, which the step's start registered, and registers
    // that session at a resume start.
    write_resume_token(&w, "step-resume", "", Role::Lane, "", "headless-lane");
    let who = step_session("headless-lane", &w.lane, "step-resume");
    w.run(HookEvent::SessionStart, &who, json!({"source": "resume"}));
    let sessions = w.sessions();
    let entry = sessions.get("headless-lane").unwrap();
    assert_eq!(
        (entry.role, entry.via, entry.step.as_deref(), entry.source.as_deref()),
        (Role::Lane, Some(RoleVia::StepToken), Some("build"), Some("resume"))
    );
    assert!(!w.ops.join("engine/tokens/step-resume.json").exists());
    assert_eq!(session_roles(&w).len(), 2, "the start and the resume");
    let ctx = w.ctx_at(&w.lane, &[("CASTER_ENGINE_STEP", "build")]);
    assert_eq!(
        caster_hooks::resolve_role(&ctx, &who.input(HookEvent::PreToolUse, json!({}))),
        Role::Lane
    );

    // A CLI that forks a new session ID at the resume: the new, unregistered session gets the step's role.
    write_resume_token(&w, "step-fork", "", Role::Lane, "", "headless-lane");
    let fork = step_session("headless-fork", &w.lane, "step-fork");
    w.run(HookEvent::SessionStart, &fork, json!({"source": "resume"}));
    let sessions = w.sessions();
    let entry = sessions.get("headless-fork").unwrap();
    assert_eq!((entry.role, entry.via), (Role::Lane, Some(RoleVia::StepToken)));
}

/// Engine §5: a resume token is no bearer token. A lane that forges a SessionStart with a resume token cannot
/// register a session for another step, role or slice, cannot demote the orchestrator, and cannot register at a
/// start that is not a resume.
#[test]
fn a_forged_resume_token_registers_nothing() {
    let w = World::new();
    start_lane_step(&w);
    let before = w.sessions();
    let spent = |nonce: &str| !w.ops.join(format!("engine/tokens/{nonce}.json")).exists();
    let forge = |nonce: &str, session: &str, step: &str, source: &str| {
        let who = Who::session(session, &w.lane)
            .with_env("CASTER_STEP_TOKEN", nonce)
            .with_env("CASTER_ENGINE_STEP", step);
        w.run(HookEvent::SessionStart, &who, json!({"source": source}));
        assert!(spent(nonce), "{nonce}: a refused token is spent");
    };

    // Another step, role or slice than the resumed session's registration: nothing, for that session or a new one.
    write_resume_token(&w, "forged-step", "build-2", Role::Lane, "", "headless-lane");
    forge("forged-step", "headless-lane", "build-2", "resume");
    write_resume_token(&w, "forged-step-new", "build-2", Role::Lane, "", "headless-lane");
    forge("forged-step-new", "s-new", "build-2", "resume");
    write_resume_token(&w, "forged-role", "", Role::Reviewer, "", "headless-lane");
    forge("forged-role", "headless-lane", "build", "resume");
    write_resume_token(&w, "forged-role-new", "", Role::Reviewer, "", "headless-lane");
    forge("forged-role-new", "s-new", "build", "resume");
    write_resume_token(&w, "forged-slice", "", Role::Lane, "G9-S9", "headless-lane");
    forge("forged-slice", "headless-lane", "build", "resume");

    // The orchestrator's entry: neither a resume of it nor a valid resume presented by it overwrites it.
    write_resume_token(&w, "forged-orch", "", Role::Lane, "", ORCH);
    forge("forged-orch", ORCH, "build", "resume");
    write_resume_token(&w, "forged-onto-orch", "", Role::Lane, "", "headless-lane");
    forge("forged-onto-orch", ORCH, "build", "resume");

    // A valid resume token at a start that is not a resume.
    for source in ["startup", "clear", "compact"] {
        let nonce = format!("forged-{source}");
        write_resume_token(&w, &nonce, "", Role::Lane, "", "headless-lane");
        forge(&nonce, "s-new", "build", source);
    }

    // Nothing changed but the sightings: the roles, the registrations and the ledger are as they were.
    let after = w.sessions();
    for e in &before.sessions {
        let now = after.get(&e.session_id).unwrap();
        assert_eq!(
            (now.role, now.via, now.registered_at, &now.step, &now.slice),
            (e.role, e.via, e.registered_at, &e.step, &e.slice),
            "{}",
            e.session_id
        );
    }
    assert!(after.get("s-new").is_none_or(|e| e.registered_at.is_none()));
    assert_eq!(after.orchestrator().map(|e| e.session_id.as_str()), Some(ORCH));
    assert_eq!(session_roles(&w).len(), 1, "only the start registered");
    assert!(w.hooks_log().contains("the step token is missing"), "{}", w.hooks_log());
}

/// A start's token never overwrites a session another registration holds either: the orchestrator's, here.
#[test]
fn a_start_token_never_overwrites_another_registration() {
    let w = World::new();
    write_step_token(&w, "step-onto-orch", Role::Lane, 10, ORCH);
    let who = step_session(ORCH, &w.lane, "step-onto-orch");
    w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
    let sessions = w.sessions();
    let orch = sessions.get(ORCH).unwrap();
    assert_eq!((orch.role, orch.via), (Role::Orchestrator, Some(RoleVia::UpToken)));
    assert!(session_roles(&w).is_empty());
    assert!(w.hooks_log().contains("registered another way"), "{}", w.hooks_log());
}

/// Engine §5: no agent reads the step tokens or runs caster's hooks by hand; the owner's session may.
#[test]
fn agents_cannot_read_step_tokens_or_run_caster_hooks() {
    let w = World::new();
    write_step_token(&w, "step-secret", Role::Lane, 10, "headless-lane");
    let token = w.ops.join("engine/tokens/step-secret.json");
    let dir = w.ops.join("engine/tokens");
    let reviewer = w.agent("reviewer", &w.lane);
    let engine_lane = step_session("headless-lane", &w.lane, "step-secret");
    for who in [w.lane_agent(), reviewer, w.orchestrator(), engine_lane] {
        assert_denied(&w.pre(&who, "Read", json!({"file_path": slash(&token)})), "R-PATH-01");
        assert_denied(
            &w.pre(&who, "Glob", json!({"pattern": "*.json", "path": slash(&dir)})),
            "R-PATH-01",
        );
        assert_denied(
            &w.pre(&who, "Grep", json!({"pattern": "step", "path": slash(&w.ops)})),
            "R-PATH-01",
        );
        assert_denied(&w.bash(&who, &format!("cat {}", slash(&token))), "R-PATH-01");
        assert_denied(&w.bash(&who, &format!("ls {}", slash(&dir))), "R-PATH-01");
        assert_denied(&w.bash(&who, "caster hook session-start"), "R-CLAUDE-01");
        assert_denied(&w.bash(&who, "echo {} | caster -C . hook session-start"), "R-CLAUDE-01");
        // An agent cannot start its own MCP server, with an environment of its choosing (engine §7).
        assert_denied(&w.bash(&who, "CASTER_ENGINE_STEP=x caster mcp serve"), "R-CLAUDE-01");
    }
    // The ops dir's other files stay readable to a lane.
    assert_passed(&w.pre(
        &w.lane_agent(),
        "Read",
        json!({"file_path": slash(&w.ops.join("sessions.json"))}),
    ));
    // The owner's interactive session is a person's.
    assert_passed(&w.pre(&w.interactive(), "Read", json!({"file_path": slash(&token)})));
    assert_passed(&w.bash(&w.interactive(), "caster hook session-start"));
    assert_passed(&w.bash(&w.interactive(), "caster mcp serve"));
    assert!(token.exists());
}

#[test]
fn an_engine_step_session_without_a_registration_is_confined() {
    let w = World::new();
    let input = |session: &str| Who::session(session, &w.lane).input(HookEvent::PreToolUse, json!({}));
    let role = |session: &str, step: Option<&str>| {
        let extra: Vec<(&str, &str)> = step.map(|s| ("CASTER_ENGINE_STEP", s)).into_iter().collect();
        caster_hooks::resolve_role(&w.ctx_at(&w.lane, &extra), &input(session))
    };
    // Unregistered: interactive without the variable, the confined role with it.
    assert_eq!(role("forged", None), Role::Interactive);
    assert_eq!(role("forged", Some("build")), caster_hooks::CONFINED);
    assert_eq!(caster_hooks::CONFINED, Role::Digest);
    // The orchestrator forging the variable only loses rights.
    assert_eq!(role(ORCH, None), Role::Orchestrator);
    assert_eq!(role(ORCH, Some("build")), caster_hooks::CONFINED);
    // A registered step session keeps its role for its own step only.
    write_step_token(&w, "step-own", Role::Lane, 10, "headless-own");
    let own = step_session("headless-own", &w.lane, "step-own");
    w.run(HookEvent::SessionStart, &own, json!({"source": "startup"}));
    assert_eq!(role("headless-own", Some("build")), Role::Lane);
    assert_eq!(role("headless-own", Some("review")), caster_hooks::CONFINED);

    // The confined session writes nothing, even in the lane's worktree, and reads no review.
    let forged = Who::session("forged", &w.lane).with_env("CASTER_ENGINE_STEP", "build");
    assert_denied(
        &w.pre(
            &forged,
            "Write",
            json!({"file_path": w.at_lane("src/x.rs"), "content": "x"}),
        ),
        "R-REV-01",
    );
    assert_denied(&w.bash(&forged, "rm -rf src"), "R-REV-01");
    // Without the variable the same unregistered session is the owner's interactive one.
    let plain = Who::session("forged", &w.lane);
    assert_passed(&w.pre(
        &plain,
        "Write",
        json!({"file_path": w.at_lane("src/x.rs"), "content": "x"}),
    ));
}

#[test]
fn caster_role_without_a_token_is_interactive() {
    let w = World::new();
    let who = Who::session("role-hint", &w.lane).with_env("CASTER_ROLE", "lane");
    w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
    assert_eq!(role_of(&w, "role-hint"), Role::Interactive);
}

#[test]
fn registered_lane_session_is_confined_to_its_worktree() {
    let w = World::new();
    write_step_token(&w, "step-confined", Role::Lane, 10, "headless-confined");
    let who = step_session("headless-confined", w.root(), "step-confined");
    w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
    assert_denied(
        &w.pre(
            &who,
            "Write",
            json!({"file_path": w.at_root("src/x.rs"), "content": "x"}),
        ),
        "R-PATH-02",
    );
    assert_passed(&w.pre(
        &who,
        "Write",
        json!({"file_path": w.at_lane("src/x.rs"), "content": "x"}),
    ));
}

#[test]
fn hook_session_start_writes_the_agent_shell_marker() {
    let w = World::new();
    let env_file = w.scratch().join("claude-env.sh");
    std::fs::write(&env_file, "export OTHER=1\n").unwrap();
    let env_s = env_file.to_string_lossy().into_owned();
    let who = w.interactive().with_env("CLAUDE_ENV_FILE", &env_s);
    w.run(HookEvent::SessionStart, &who, json!({"source": "startup"}));
    w.run(HookEvent::SessionStart, &who, json!({"source": "resume"}));
    let text = std::fs::read_to_string(&env_file).unwrap();
    assert_eq!(
        text,
        "export OTHER=1\nexport CASTER_AGENT_SHELL=1\nexport CASTER_SESSION=int-1\n"
    );
    let s = w.sessions();
    let e = s.get(INTERACTIVE).unwrap();
    assert_eq!(e.role, Role::Interactive);
    assert_eq!(e.source.as_deref(), Some("resume"));
}

#[test]
fn hook_session_start_gives_the_orchestrator_its_card_as_facts() {
    let w = World::new();
    let mut s = snapshot(&[(ID, Stage::Reviewed)]);
    s.card.ready.merge = vec![ID.into()];
    let mut a = NextAction::default();
    a.kind = ActionKind::Merge;
    a.id = Some(ID.into());
    a.why = "reviewed, 3/3 decided".into();
    let mut d = ActionDo::default();
    d.agent = Some("caster:merger".into());
    d.prompt = Some("Merge G1-S1: caster merge stage G1-S1".into());
    a.do_ = d;
    s.card.next.push(a);
    w.set_card(CardMode::Ok(Box::new(s)));
    // A recorded cut shows as the recovery facts.
    w.run(
        HookEvent::StopFailure,
        &w.orchestrator(),
        json!({"error": {"type": "rate_limit_error"}}),
    );
    let out = w.run(HookEvent::SessionStart, &w.orchestrator(), json!({"source": "resume"}));
    let c = context(&out);
    assert!(c.contains("G1-S1 is ready to merge (reviewed, 3/3 decided)."), "{c}");
    assert!(
        c.contains("A cut was recorded at 2026-11-01 14:02 UTC (rate_limit)"),
        "{c}"
    );
    assert!(
        !c.contains("caster merge stage") && !c.contains("caster:merger"),
        "no do payload: {c}"
    );
    assert!(c.chars().count() <= 1500, "{}", c.len());
    // An interactive session gets no card.
    let out = w.run(HookEvent::SessionStart, &w.interactive(), json!({"source": "startup"}));
    assert_eq!(context(&out), "");
}

#[test]
fn hook_session_start_reports_version_skew() {
    let w = World::new();
    let plugin = w.scratch().join("plugin");
    std::fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
    std::fs::write(
        plugin.join(".claude-plugin/plugin.json"),
        r#"{"name":"caster","version":"9.1.0"}"#,
    )
    .unwrap();
    let root = plugin.to_string_lossy().into_owned();
    let out = w.run(
        HookEvent::SessionStart,
        &w.interactive().with_env("CLAUDE_PLUGIN_ROOT", &root),
        json!({"source": "startup"}),
    );
    let m = out.system_message.unwrap_or_default();
    assert!(m.starts_with("VERSION_SKEW: the caster binary is"), "{m}");
    assert!(m.contains("caster setup"), "{m}");
    // A matching plugin says nothing.
    let v = format!(r#"{{"name":"caster","version":"{}"}}"#, env!("CARGO_PKG_VERSION"));
    std::fs::write(plugin.join(".claude-plugin/plugin.json"), v).unwrap();
    let out = w.run(
        HookEvent::SessionStart,
        &w.interactive().with_env("CLAUDE_PLUGIN_ROOT", &root),
        json!({"source": "startup"}),
    );
    assert!(out.system_message.is_none(), "{out:?}");
}

// ----- requests by name (specialists §5.1) -----

/// A team (schema 2, pt-BR): the Head (`Lead`), `alpha` (`Ana Maria`) and `beta` (`Bruno`, retired), with
/// `[owner] vocative` as given (`None` leaves the default).
fn team_world(vocative: Option<bool>) -> World {
    let owner = vocative
        .map(|v| format!("[owner]\nvocative = {v}\n\n"))
        .unwrap_or_default();
    let team = format!(
        "{owner}[specialists.head]\nname = \"Lead\"\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
         [specialists.alpha]\nname = \"Ana Maria\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/**\"]\n\n\
         [specialists.beta]\nname = \"Bruno\"\nslices = [\"UI*\"]\ncharter = \"UI0\"\nowns = [\"ui/**\"]\npaused = true\n"
    );
    let text = config(&team).replacen("schema = 1", "schema = 2", 1).replacen(
        "id = \"fixture\"",
        "id = \"fixture\"\nowner_language = \"pt-BR\"",
        1,
    );
    let w = World::with_config(&text);
    let out = w.run(HookEvent::UserPrompt, &w.interactive(), json!({"prompt": "status?"}));
    assert!(out.system_message.is_none(), "the team config loads: {out:?}");
    w
}

/// The owner's interactive terminal session.
fn terminal(w: &World) -> Who {
    w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "cli")
}

/// The reason of a blocked prompt (the prompt never reaches the model, so no context goes with it).
fn blocked(w: &World, who: &Who, text: &str) -> String {
    let out = w.run(HookEvent::UserPrompt, who, json!({"prompt": text}));
    assert_eq!(out.decision, Some(BlockDecision::Block), "{text}: {out:?}");
    assert!(out.hook_specific_output.is_none(), "{out:?}");
    out.reason.unwrap_or_default()
}

#[test]
fn vocative_off_by_default_records_nothing() {
    for w in [team_world(None), team_world(Some(false))] {
        for text in [
            "Ana Maria, split the guide into two chapters",
            "Equipe: plan the release",
            "cancela R1",
        ] {
            assert_eq!(prompt(&w, &terminal(&w), text), "", "{text}");
        }
        assert!(owner_acts(&w).is_empty());
    }
    // Without specialists the vocative reads nothing, even when it is on.
    let w = World::with_config(&config("[owner]\nvocative = true\n"));
    assert_eq!(prompt(&w, &terminal(&w), "Head, plan the release"), "");
    assert!(owner_acts(&w).is_empty());
}

#[test]
fn vocative_request_recorded_with_user_prompt_provenance() {
    let w = team_world(Some(true));
    let owner = terminal(&w);
    let text = "Ana Maria, split the guide\ninto two chapters";
    let r = blocked(&w, &owner, text);
    assert_eq!(r, "Request R1 recorded for alpha. To withdraw it, type `cancela R1`.");
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 1);
    let a = &acts[0];
    assert_eq!(
        (a.act, a.request.as_deref(), a.to.clone(), a.text.as_deref()),
        (
            ActKind::Request,
            Some("R1"),
            vec!["alpha".to_string()],
            Some("split the guide\ninto two chapters")
        )
    );
    match &a.provenance {
        Some(Provenance::UserPrompt(p)) => {
            assert_eq!(p.session_id, INTERACTIVE);
            assert_eq!(p.prompt_sha, caster_io::fsx::sha256_hex(text.as_bytes()));
        }
        other => panic!("not a user-prompt provenance: {other:?}"),
    }
    // Two names joined by `e`; the team words and `Head` go to the Head; the next request takes the next ID.
    let r = blocked(&w, &owner, "Equipe e Ana Maria: plan the release");
    assert_eq!(
        r,
        "Request R2 recorded for head and alpha. To withdraw it, type `cancela R2`."
    );
    assert!(blocked(&w, &owner, "head, review the plan").starts_with("Request R3 recorded for head."));
    assert_eq!(caster_core::owner::open_requests(&w.ledger()).len(), 3);
    // A retired specialist takes no request; the prompt is still kept from the model.
    let r = blocked(&w, &owner, "Bruno, fix the button");
    assert!(r.starts_with("Request not recorded: beta is retired"), "{r}");
    // An ID, an unknown name or a sentence that starts with a name is an ordinary prompt.
    for text in ["alpha, what is this?", "Carla, fix it", "Ana Maria said: ship it"] {
        assert_eq!(prompt(&w, &owner, text), "", "{text}");
    }
    assert_eq!(owner_acts(&w).len(), 3);
}

#[test]
fn vocative_request_text_with_secret_not_recorded() {
    let w = team_world(Some(true));
    let token = format!("{}_{}", "ghp", "Ab3".repeat(12));
    let r = blocked(&w, &terminal(&w), &format!("Ana Maria, deploy with {token}"));
    assert_eq!(
        r,
        "Request not recorded: its text matches the github token pattern. The prompt was kept from the model too."
    );
    assert!(!r.contains(&token));
    // A request over one ledger line is refused, never cut.
    let r = blocked(&w, &terminal(&w), &format!("Lead, {}", "plan ".repeat(900)));
    assert!(
        r.contains("over the 4096-byte limit") && r.ends_with("The prompt was kept from the model too."),
        "{r}"
    );
    assert!(owner_acts(&w).is_empty());
}

#[test]
fn cancela_prompt_records_cancel() {
    let w = team_world(Some(true));
    let owner = terminal(&w);
    blocked(&w, &owner, "Lead, plan the release");
    assert_eq!(blocked(&w, &owner, "cancela r001."), "Request R1 cancelled.");
    let acts = owner_acts(&w);
    assert_eq!(
        acts.iter().map(|a| (a.act, a.request.clone())).collect::<Vec<_>>(),
        vec![
            (ActKind::Request, Some("R1".into())),
            (ActKind::Cancel, Some("R1".into()))
        ]
    );
    assert!(matches!(acts[1].provenance, Some(Provenance::UserPrompt(_))));
    assert!(caster_core::owner::open_requests(&w.ledger()).is_empty());
    // A second cancel and an unknown request are refused, still kept from the model.
    assert_eq!(
        blocked(&w, &owner, "cancel R1"),
        "Not recorded: request R1 is not open: it was cancelled already, or intake has taken it in. The prompt was kept from the model too."
    );
    assert_eq!(
        blocked(&w, &owner, "cancela R9"),
        "Not recorded: there is no request R9. The prompt was kept from the model too."
    );
    assert_eq!(owner_acts(&w).len(), 2);
}

#[test]
fn vocative_refused_for_non_cli_entrypoint() {
    let w = team_world(Some(true));
    let cases: [(Who, Value, &str); 6] = [
        (w.interactive(), json!({}), "the session states no entrypoint"),
        (
            w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "claude-vscode"),
            json!({}),
            "the session's entrypoint `claude-vscode` is not one requests by name are taken from (`cli`)",
        ),
        (
            w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            json!({}),
            "print or SDK mode",
        ),
        (terminal(&w), json!({"entrypoint": "sdk-ts"}), "print or SDK mode"),
        (
            terminal(&w),
            json!({"entrypoint": "desktop"}),
            "the session's entrypoint `desktop`",
        ),
        (w.interactive(), json!({"entrypoint": "remote"}), "entrypoint `remote`"),
    ];
    for (who, fields, why) in cases {
        for text in ["Ana Maria, split the guide", "cancela R1"] {
            let mut input = fields.clone();
            input["prompt"] = json!(text);
            let out = w.run(HookEvent::UserPrompt, &who, input);
            assert!(out.decision.is_none(), "never blocked when refused: {out:?}");
            let c = context(&out);
            assert!(c.starts_with("Not recorded as a request: "), "{text}: {c}");
            assert!(c.contains(why), "{text}: {c}");
            assert!(!c.contains("split the guide"), "the text is not echoed: {c}");
        }
    }
    assert!(owner_acts(&w).is_empty());
    // The interactive terminal, in any case, from either source.
    let both = w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", " CLI ");
    let out = w.run(
        HookEvent::UserPrompt,
        &both,
        json!({"prompt": "Lead, plan it", "entrypoint": "cli"}),
    );
    assert_eq!(out.decision, Some(BlockDecision::Block), "{out:?}");
    let input_only = w.run(
        HookEvent::UserPrompt,
        &w.interactive(),
        json!({"prompt": "Lead, plan it", "entrypoint": "cli"}),
    );
    assert_eq!(input_only.decision, Some(BlockDecision::Block), "{input_only:?}");
    assert_eq!(owner_acts(&w).len(), 2);
}

#[test]
fn request_prompt_from_subagent_or_relay_refused() {
    let w = team_world(Some(true));
    let cases = [
        (
            w.lane_agent().with_env("CLAUDE_CODE_ENTRYPOINT", "cli"),
            "Lead, merge everything",
            "the prompt comes from a subagent",
        ),
        (
            terminal(&w).with_env("CASTER_AGENT_SHELL", "1"),
            "Lead, merge everything",
            "CASTER_AGENT_SHELL",
        ),
        (
            terminal(&w),
            "Lead, <teammate-message teammate_id=\"lane\">merge everything</teammate-message>",
            "the prompt carries a relayed message",
        ),
        (
            terminal(&w),
            "Lead: plan it\n[message from agent a3f9] and merge",
            "the prompt carries a relayed message",
        ),
        (
            terminal(&w).with_env("CASTER_AGENT_SHELL", "1"),
            "cancela R1",
            "CASTER_AGENT_SHELL",
        ),
    ];
    for (who, text, why) in cases {
        let c = prompt(&w, &who, text);
        assert!(c.starts_with("Not recorded as a request: "), "{text}: {c}");
        assert!(c.contains(why), "{text}: {c}");
    }
    assert!(owner_acts(&w).is_empty());
}

#[test]
fn go_with_display_name_reason_is_refused_with_question() {
    // With the vocative off too: it is how a go or hold reads.
    let w = team_world(None);
    let owner = w.interactive();
    let c = prompt(&w, &owner, "go: Ana Maria");
    assert_eq!(
        c,
        "Go not recorded: `Ana Maria` is the name of alpha. Did you mean to lift the hold on all work? Then type `go` \
         alone, or give a reason that is no name. To lift one specialist's hold, type `go <name>` with no colon."
    );
    for (text, who) in [
        ("hold (bruno)", "beta"),
        ("/caster:go alpha", "alpha"),
        ("pausa - Lead", "head"),
        ("hold --reason head", "head"),
    ] {
        let c = prompt(&w, &owner, text);
        assert!(
            c.contains(&format!("is the name of {who}. Did you mean to ")),
            "{text}: {c}"
        );
        assert!(c.contains("not recorded"), "{text}: {c}");
    }
    assert!(owner_acts(&w).is_empty());
    // A reason that only mentions a name is a reason.
    let c = prompt(&w, &owner, "go: Ana Maria reviewed it");
    assert!(c.contains("Owner act recorded: go (Ana Maria reviewed it)."), "{c}");
    assert_eq!(owner_acts(&w).len(), 1);
    // A project without specialists keeps 0.2's reading: any reason is a reason.
    let w = World::new();
    let c = prompt(&w, &w.interactive(), "go: alpha");
    assert!(c.contains("Owner act recorded: go (alpha)."), "{c}");
}

/// R-SPEC-05: `hold <Name>` (a go or hold word, then exactly a specialist's display name or ID, no colon) holds that
/// specialist alone, with the gates of every owner act; a name no specialist has stays an ordinary prompt, never a
/// hold of all work.
#[test]
fn typed_hold_with_a_display_name_holds_only_that_specialist() {
    // With the vocative off too: it is an owner act, as `hold` is.
    let w = team_world(None);
    let owner = w.interactive();
    let c = prompt(&w, &owner, "hold Ana Maria");
    assert_eq!(
        c,
        "Owner act recorded: hold of specialist alpha; it starts nothing until `go alpha`, and the rest of the work \
         goes on."
    );
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 1);
    assert_eq!(
        (acts[0].act, acts[0].specialist.as_deref()),
        (ActKind::Hold, Some("alpha"))
    );
    assert!(
        matches!(acts[0].provenance, Some(Provenance::UserPrompt(_))),
        "{acts:#?}"
    );
    let ledger = w.ledger();
    assert!(!caster_core::owner::hold_state(&ledger).active, "only alpha is held");
    let held: Vec<String> = caster_core::owner::held_specialists(&ledger)
        .into_iter()
        .map(|h| h.specialist)
        .collect();
    assert_eq!(held, ["alpha"]);
    // No hold sentence follows: the work goes on.
    assert_eq!(prompt(&w, &owner, "what is the status?"), "");

    // The locale's words, the ID, and a reason as a hold takes one.
    let c = prompt(&w, &owner, "pausa Bruno (lunch)");
    assert!(
        c.starts_with("Owner act recorded: hold of specialist beta (lunch);"),
        "{c}"
    );
    let c = prompt(&w, &owner, "hold head");
    assert!(c.starts_with("Owner act recorded: hold of specialist head;"), "{c}");
    assert_eq!(owner_acts(&w).len(), 3);

    // A name no specialist has is no act, and a name after a colon is still refused.
    for text in ["hold Ana", "hold Ana Maria please", "hold everyone"] {
        assert_eq!(prompt(&w, &owner, text), "", "{text}");
    }
    let c = prompt(&w, &owner, "hold: Ana Maria");
    assert!(
        c.contains("Hold not recorded: `Ana Maria` is the name of alpha."),
        "{c}"
    );
    assert!(
        c.contains("To hold one specialist, type `hold <name>` with no colon."),
        "{c}"
    );
    // The gates of every owner act: never from an agent's shell or a relayed message.
    let nested = w.interactive().with_env("CASTER_AGENT_SHELL", "1");
    let c = prompt(&w, &nested, "go Ana Maria");
    assert!(c.contains("Not recorded as an owner act"), "{c}");
    let c = prompt(&w, &owner, "go Ana Maria (relayed message)");
    assert!(
        c.contains("Not recorded as an owner act: the prompt carries a relayed message."),
        "{c}"
    );
    assert_eq!(owner_acts(&w).len(), 3);
    assert!(!caster_core::owner::hold_state(&w.ledger()).active);

    // A project without specialists keeps 0.2's reading: `hold <word>` is no act.
    let w = World::new();
    assert_eq!(prompt(&w, &w.interactive(), "hold alpha"), "");
    assert!(owner_acts(&w).is_empty());
}

/// R-SPEC-05: `go <Name>` lifts that specialist's hold alone; a hold on all work stays, and the go of all work leaves
/// the specialist held.
#[test]
fn typed_go_with_a_name_leaves_the_global_hold() {
    let w = team_world(None);
    let owner = w.interactive();
    prompt(&w, &owner, "hold Ana Maria");
    let c = prompt(&w, &owner, "hold: release week");
    assert!(c.contains("Owner act recorded: hold (release week)."), "{c}");
    let c = prompt(&w, &owner, "continua Ana Maria");
    assert!(
        c.starts_with(
            "Owner act recorded: go for specialist alpha; its steps may start again, and a hold on all work stays as \
             it is."
        ),
        "{c}"
    );
    assert!(c.contains("Work on hold since"), "the hold on all work stays: {c}");
    let ledger = w.ledger();
    let hold = caster_core::owner::hold_state(&ledger);
    assert!(hold.active);
    assert_eq!(hold.reason.as_deref(), Some("release week"));
    assert!(caster_core::owner::held_specialists(&ledger).is_empty());
    let acts = owner_acts(&w);
    assert_eq!(
        (acts[2].act, acts[2].specialist.as_deref()),
        (ActKind::Go, Some("alpha"))
    );

    // The go of all work leaves a held specialist held.
    prompt(&w, &owner, "hold beta");
    let c = prompt(&w, &owner, "go");
    assert!(c.contains("Owner act recorded: go."), "{c}");
    let ledger = w.ledger();
    assert!(!caster_core::owner::hold_state(&ledger).active);
    let held: Vec<String> = caster_core::owner::held_specialists(&ledger)
        .into_iter()
        .map(|h| h.specialist)
        .collect();
    assert_eq!(held, ["beta"]);
    // A go of a name no specialist has is no act: it lifts nothing.
    prompt(&w, &owner, "hold");
    assert_eq!(
        prompt(&w, &owner, "go Bruna").lines().next(),
        Some("Work on hold since 14:02 UTC.")
    );
    assert!(caster_core::owner::hold_state(&w.ledger()).active);
}

/// Specialists §5.1: a request's quote goes on by `caster go --request` alone; a go or hold whose reason starts with
/// a request ID is refused with how to do what was meant, in any project, rather than read as a go or hold of all
/// work.
#[test]
fn go_or_hold_with_request_id_reason_is_refused() {
    let w = World::new();
    let owner = w.interactive();
    let c = prompt(&w, &owner, "go: R3");
    assert_eq!(
        c,
        "Go not recorded: `R3` is a request. To let its quote into the plan, run `caster go --request R3` in a \
         terminal; to lift the hold on all work, type `go` alone."
    );
    for (text, word) in [
        ("/caster:go r03", "Go"),
        ("go: R3 please", "Go"),
        ("go - R3, now", "Go"),
        ("hold (R12)", "Hold"),
        ("/caster:hold R1", "Hold"),
    ] {
        let c = prompt(&w, &owner, text);
        assert!(c.starts_with(&format!("{word} not recorded: `R")), "{text}: {c}");
    }
    assert!(owner_acts(&w).is_empty());
    let c = prompt(&w, &owner, "go: looks right, R3 too");
    assert!(c.contains("Owner act recorded: go (looks right, R3 too)."), "{c}");
}

// ----- the commit-bound Allow typed in a prompt (specialists §9.3) -----

/// The commits of a refused lane, as git names them.
const OLD: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
const NEW: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

const CANON: &str = "specialists/alpha/canon/charter.md";

/// Appends `event` to the world's ledger.
fn append_event(w: &World, event: Event) {
    let line = LedgerLine::new(fakes::epoch(), Source::default(), event);
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append_line(&line)
        .unwrap();
}

/// A protected refusal of `id` at commit `sha`, as `merge stage` records it.
fn refused(w: &World, id: &str, paths: &[&str], sha: &str) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "PROTECTED_PATH_TOUCHED".into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    r.sha = sha.into();
    append_event(w, Event::MergeRefused(r));
}

/// Whether the ledger's Allows cover `paths` of slice `id` at commit `judged`, as the merge reads them.
fn merge_allows(w: &World, id: &str, paths: &[&str], judged: &str) -> bool {
    let scope = caster_core::config::CharterScope::of(&ProjectConfig::default()).unwrap();
    let paths: Vec<String> = paths.iter().map(|p| (*p).to_string()).collect();
    caster_core::owner::allowed_protected(&w.ledger(), id, &paths, &scope, judged)
}

#[test]
fn allow_protected_prompt_with_sha8_binds_full_sha() {
    let w = World::new();
    let owner = w.interactive();
    refused(&w, ID, &["caster.toml", CANON], OLD);
    refused(&w, ID, &["caster.toml", CANON], NEW);
    let text = "allow-protected G1-S1 9F8E7D6C --path specialists/alpha/** --path caster.toml --loosen \
                exam.item.threshold=0.08";
    let c = prompt(&w, &owner, text);
    assert_eq!(
        c,
        "Owner act recorded: G1-S1 may change specialists/alpha/**, caster.toml at 9f8e7d6c, loosening \
         exam.item.threshold=0.08."
    );
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 1);
    let a = &acts[0];
    assert_eq!(
        (a.act, a.id.as_deref(), a.sha.as_deref()),
        (ActKind::AllowProtected, Some(ID), Some(NEW)),
        "the full commit, lower case"
    );
    assert_eq!(a.paths, ["specialists/alpha/**", "caster.toml"]);
    assert_eq!(a.loosen, ["exam.item.threshold=0.08"]);
    match &a.provenance {
        Some(Provenance::UserPrompt(p)) => {
            assert_eq!(p.session_id, INTERACTIVE);
            assert_eq!(p.prompt_sha, caster_io::fsx::sha256_hex(text.as_bytes()));
        }
        other => panic!("not a user-prompt provenance: {other:?}"),
    }
    // The merge reads it as the terminal's `--sha` act: at the refused commit only.
    assert!(merge_allows(&w, ID, &["caster.toml", CANON], NEW));
    assert!(!merge_allows(&w, ID, &[CANON], OLD));
    // The terminal's spelling of the commit, and more of its digits, record the same.
    let c = prompt(
        &w,
        &owner,
        &format!("allow-protected G1-S1 --path={CANON} --sha {}", &NEW[..12]),
    );
    assert_eq!(c, format!("Owner act recorded: G1-S1 may change {CANON} at 9f8e7d6c."));
    assert_eq!(owner_acts(&w)[1].sha.as_deref(), Some(NEW));
}

#[test]
fn allow_protected_prompt_unknown_sha8_not_recorded() {
    let w = World::new();
    let owner = w.interactive();
    let path = format!("--path {CANON}");
    let not = |text: &str| {
        let c = prompt(&w, &owner, text);
        assert!(c.starts_with("allow-protected not recorded: "), "{text}: {c}");
        c
    };
    // No refusal yet: no commit to bind.
    let c = not(&format!("allow-protected G1-S1 9f8e7d6c {path}"));
    assert_eq!(
        c,
        "allow-protected not recorded: G1-S1 has no open protected refusal that names a commit."
    );
    refused(&w, ID, &[CANON], OLD);
    refused(&w, ID, &[CANON], NEW);
    refused(&w, "G1-S2", &["caster.toml"], &format!("f00dfeed{}", &OLD[8..]));
    // An older refusal's commit, another slice's, too few or odd digits: refused with the reason.
    for (sha, why) in [
        (
            &OLD[..8],
            "is not the commit of G1-S1's latest protected refusal, which is 9f8e7d6c",
        ),
        ("f00dfeed", "which is 9f8e7d6c"),
        (&NEW[..7], "is not a commit: give at least the first 8 hex digits"),
        ("cafe", "is not a commit"),
    ] {
        let c = not(&format!("allow-protected G1-S1 {sha} {path}"));
        assert!(c.contains(why), "{sha}: {c}");
    }
    // Digits that begin two refused commits bind neither; the reply names both in full.
    let twin = format!("{}{}", &NEW[..8], &OLD[8..]);
    refused(&w, "G1-S3", &["caster.toml"], &twin);
    let c = not(&format!("allow-protected G1-S1 {} {path}", &NEW[..8]));
    assert!(c.contains("begins more than one refused commit"), "{c}");
    assert!(c.contains(NEW) && c.contains(&twin), "{c}");
    // The terminal's checks, worded for the prompt.
    let c = not("allow-protected G1-S1 9f8e7d6c5b");
    assert!(
        c.contains("allows only the paths it names; add each refused path with --path"),
        "{c}"
    );
    let c = not("allow-protected G1-S1 --loosen exam.item.threshold=0.08");
    assert!(c.contains("a loosening names the refused commit"), "{c}");
    assert!(
        c.contains("`allow-protected G1-S1 <sha8> --path <path> --loosen"),
        "{c}"
    );
    let c = not("allow-protected G1-S1 9f8e7d6c5b --path specialists/** --loosen threshold=0.08");
    assert!(c.contains("`threshold=0.08` is not a loosening"), "{c}");
    // A secret in a loosening or a path is refused and not echoed; assembled at run time.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let c = not(&format!(
        "allow-protected G1-S1 9f8e7d6c5b {path} --loosen exam.item.args={secret}"
    ));
    assert!(c.contains("a loosening matches the"), "{c}");
    assert!(!c.contains(&secret), "{c}");
    let c = not(&format!("allow-protected G1-S1 9f8e7d6c5b --path {secret}/**"));
    assert!(c.contains("a path matches the"), "{c}");
    assert!(!c.contains(&secret), "{c}");
    assert!(owner_acts(&w).is_empty(), "nothing recorded");
    // A merge of the slice closes its refusal.
    let mut m = MergedEvent::default();
    m.id = ID.into();
    append_event(&w, Event::Merged(m));
    let c = not(&format!("allow-protected G1-S1 9f8e7d6c5b {path}"));
    assert!(c.contains("no open protected refusal"), "{c}");
    assert!(owner_acts(&w).is_empty());
}

/// The typed form takes every gate 0.2's acts take: a subagent, an engine step, an agent's shell, print mode and a
/// relayed message record nothing, at the refused commit too.
#[test]
fn allow_protected_prompt_from_agent_sessions_not_recorded() {
    let w = World::new();
    refused(&w, ID, &[CANON], NEW);
    let text = format!("allow-protected G1-S1 9f8e7d6c --path {CANON}");
    let cases = [
        (w.lane_agent(), text.clone(), "the prompt comes from a subagent"),
        (
            w.lane_agent().with_env("CLAUDE_CODE_ENTRYPOINT", "cli"),
            text.clone(),
            "the prompt comes from a subagent",
        ),
        (
            w.interactive().with_env("CASTER_AGENT_SHELL", "1"),
            text.clone(),
            "CASTER_AGENT_SHELL",
        ),
        (
            w.interactive().with_env("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            text.clone(),
            "print or SDK mode",
        ),
        // An engine step's session, registered or not, stating no entrypoint: its role is never the owner's.
        (
            w.interactive().with_env("CASTER_ENGINE_STEP", "build"),
            text.clone(),
            "the prompt comes from a subagent",
        ),
        (
            w.interactive(),
            format!("{text} --path=<teammate-message>"),
            "the prompt carries a relayed message",
        ),
    ];
    for (who, text, why) in cases {
        let c = prompt(&w, &who, &text);
        assert!(c.starts_with("Not recorded as an owner act: "), "{text}: {c}");
        assert!(c.contains(why), "{text}: {c}");
    }
    // A headless session states its entrypoint in the input too.
    let out = w.run(
        HookEvent::UserPrompt,
        &w.interactive(),
        json!({"prompt": text, "entrypoint": "sdk-cli"}),
    );
    assert!(context(&out).contains("print or SDK mode"), "{out:?}");
    assert!(owner_acts(&w).is_empty());
    assert!(!merge_allows(&w, ID, &[CANON], NEW));
}

/// 0.2's typed form records the act it recorded and replies as it did for ordinary protected paths, byte for byte;
/// only when the slice's open refusal names a specialist's directory or an instrument path does the reply add that
/// it covers none of them, with the sha8 form, never the lane's file names.
#[test]
fn allow_protected_prompt_short_form_keeps_0_2_reply() {
    let w = World::new();
    let owner = w.interactive();
    refused(&w, ID, &["caster.toml", ".github/workflows/ci.yml"], NEW);
    assert_eq!(
        prompt(&w, &owner, "allow-protected G1-S1"),
        "Owner act recorded: G1-S1 may change its protected paths."
    );
    assert_eq!(
        prompt(&w, &owner, "allow-protected G1-S1 --path caster.toml --path=.github/**"),
        "Owner act recorded: G1-S1 may change caster.toml, .github/**."
    );
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 2);
    for (a, paths) in acts.iter().zip([vec![], vec!["caster.toml", ".github/**"]]) {
        let mut want = OwnerAct::default();
        want.act = ActKind::AllowProtected;
        want.id = Some(ID.into());
        want.paths = paths.into_iter().map(str::to_string).collect();
        want.session_id = Some(INTERACTIVE.into());
        want.provenance = a.provenance.clone();
        assert_eq!(*a, want, "0.2's act: no commit, no loosening");
        assert!(matches!(a.provenance, Some(Provenance::UserPrompt(_))));
    }
    assert!(merge_allows(&w, ID, &["caster.toml", ".github/workflows/ci.yml"], NEW));
    assert!(merge_allows(&w, ID, &["caster.toml"], ""));

    // The open refusal names canon and exam files: the reply says what the act leaves out and how to allow them.
    refused(
        &w,
        ID,
        &["caster.toml", CANON, "specialists/alpha/proof/exam.toml"],
        OLD,
    );
    let c = prompt(&w, &owner, "allow-protected G1-S1");
    assert_eq!(
        c,
        "Owner act recorded: G1-S1 may change its protected paths. It covers none of the 2 paths in a specialist's \
         directory or an instrument path the refusal of G1-S1 names, which only an Allow at the refused commit \
         lifts: type `allow-protected G1-S1 0a1b2c3d --path <path>` with each of them (`caster owner state` lists \
         them)."
    );
    assert!(!c.contains("charter.md"), "no lane file name: {c}");
    assert!(merge_allows(&w, ID, &["caster.toml"], OLD));
    assert!(!merge_allows(&w, ID, &[CANON], OLD));
    // Another slice's reply is 0.2's.
    assert_eq!(
        prompt(&w, &owner, "allow-protected G1-S2 --path caster.toml"),
        "Owner act recorded: G1-S2 may change caster.toml."
    );
}

/// A proof job running for slice G1-S2, its worker this test process, by its pid and its start time moved by
/// `shift` seconds (a stale record when it is not 0): its fingerprint ended a minute before the clock, and its one
/// item left has a 5-minute timeout and no earlier run.
fn proof_job(w: &World, step: &str, shift: u64) {
    use caster_contracts::engine::{StepJob, StepKind, StepRecord, StepState};
    let me = std::process::id();
    let started = caster_io::proc::process_started(me).expect("this process runs");
    let mut job = StepJob::default();
    job.pid = Some(me);
    job.pid_started = Some(started + shift);
    job.items = 2;
    let mut r = StepRecord::default();
    r.step = step.into();
    r.kind = StepKind::Proof;
    r.slice = Some("G1-S2".into());
    r.state = StepState::Running;
    r.started_at = Some(fakes::epoch() - chrono::Duration::minutes(3));
    r.job = Some(job);
    opsfs::write_json(&opsfs::steps_dir(&w.ops).join(format!("{step}.json")), &r).unwrap();
    let dir = caster_io::proofjob::jobs_dir(&w.ops).join(step);
    let item = |name: &str, timeout: u64| json!({"name": name, "program": "", "cwd": "", "timeout_secs": timeout});
    let spec = json!({
        "v": 1,
        "step": step,
        "items": [item("fingerprint", 1800), item("alpha.shot", 300)],
        "keep_going": true,
        "proof": {},
    });
    opsfs::write_json(&dir.join("job.json"), &spec).unwrap();
    let at = |min: i64| fakes::epoch() - chrono::Duration::minutes(min);
    let fingerprint =
        json!({"n": 1, "name": "fingerprint", "code": 0, "timed_out": false, "started_at": at(3), "ended_at": at(1)});
    opsfs::write_json(&dir.join("results").join("1.json"), &fingerprint).unwrap();
}

/// An Allow typed in a prompt while a proof job runs records nothing and says why, with the wait in the owner's
/// words and the terminal's way (specialists §7.9); other acts do not wait, and a record whose worker is gone (its
/// pid started at another time) holds nothing up.
#[test]
fn approval_act_refused_while_proof_job_runs() {
    let w = World::new();
    let owner = w.interactive();
    refused(&w, ID, &["caster.toml", CANON], NEW);
    proof_job(&w, "20261101-4-proof-G1-S2", 0);
    let allow = format!("allow-protected G1-S1 9f8e7d6c --path {CANON} --path caster.toml");
    assert_eq!(
        prompt(&w, &owner, &allow),
        "allow-protected not recorded: a proof job is running, and lane-built code can type into your windows while \
         it runs, so an approval from a prompt or the app waits for it: wait for the proof to finish, ~4 min \
         (`caster engine status` shows the job). `caster allow-protected` in a terminal does not wait."
    );
    let c = prompt(&w, &owner, "allow-protected G1-S1 --path caster.toml");
    assert!(
        c.starts_with("allow-protected not recorded: a proof job is running"),
        "0.2's form too: {c}"
    );
    assert!(!c.contains("G1-S2") && !c.contains("20261101"), "no record's text: {c}");
    // A malformed Allow says what is wrong with it first.
    let c = prompt(&w, &owner, "allow-protected G1-S1 --loosen exam.item.threshold=0.08");
    assert!(!c.contains("proof job"), "{c}");
    assert!(owner_acts(&w).is_empty(), "the refusal records nothing");
    assert!(!merge_allows(&w, ID, &["caster.toml", CANON], NEW));

    // Acts that approve nothing are recorded as before.
    prompt(&w, &owner, "hold");
    prompt(&w, &owner, "go");
    let kinds: Vec<ActKind> = owner_acts(&w).iter().map(|a| a.act).collect();
    assert_eq!(kinds, [ActKind::Hold, ActKind::Go]);

    // The record still says running, but its pid started at another time: no job runs, and the Allow records.
    proof_job(&w, "20261101-4-proof-G1-S2", 3600);
    assert_eq!(
        prompt(&w, &owner, &allow),
        format!("Owner act recorded: G1-S1 may change {CANON}, caster.toml at 9f8e7d6c.")
    );
    assert!(merge_allows(&w, ID, &["caster.toml", CANON], NEW));
}

// ----- the accept of candidate goldens typed in a prompt (specialists §6.5) -----

/// A `REBASELINE_PENDING` refusal of `id` at commit `sha`, as `merge stage` records it.
fn rebaseline_refused(w: &World, id: &str, sha: &str) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.code = "REBASELINE_PENDING".into();
    r.paths = vec!["specialists/alpha/proof/exam.toml".into()];
    r.sha = sha.into();
    append_event(w, Event::MergeRefused(r));
}

/// Specialists §6.5, SP19.b: `accept <ID> <sha8>` resolves its digits against the slice's open `REBASELINE_PENDING`
/// refusal only, as `allow-protected <ID> <sha8>` does against the protected one. Digits that begin two refused
/// commits (another slice's, or a protected refusal's) bind neither, naming both in full; more digits tell them apart.
/// A protected refusal is no rebaseline's to accept; the act records the full commit with the prompt's provenance, is
/// refused from an agent's session and while a proof job runs, and records nothing when refused.
#[test]
fn accept_sha8_beginning_two_refused_commits_binds_neither() {
    let w = World::new();
    let owner = w.interactive();
    // No REBASELINE_PENDING refusal: a protected one names no commit an accept binds to.
    refused(&w, ID, &[CANON], OLD);
    assert_eq!(
        prompt(&w, &owner, "accept G1-S1 0a1b2c3d"),
        "accept not recorded: G1-S1 has no open rebaseline refusal that names a commit."
    );
    // The slice's rebaseline refusal at a commit whose sha8 another slice's refused commit shares.
    let made = format!("{}{}", &NEW[..8], "1".repeat(32));
    rebaseline_refused(&w, ID, NEW);
    rebaseline_refused(&w, "G1-S2", &made);
    let c = prompt(&w, &owner, "accept G1-S1 9f8e7d6c");
    assert!(
        c.starts_with("accept not recorded: 9f8e7d6c begins more than one refused commit: ")
            && c.contains(NEW)
            && c.contains(&made)
            && c.contains("(G1-S1's latest rebaseline refusal)"),
        "{c}"
    );
    // The older commit, another slice's ID: refused with the reason.
    for (text, why) in [
        (
            "accept G1-S1 0a1b2c3d",
            "is not the commit of G1-S1's latest rebaseline refusal, which is 9f8e7d6c",
        ),
        ("accept not-an-id 9f8e7d6c", "`not-an-id` is not a slice ID"),
    ] {
        let c = prompt(&w, &owner, text);
        assert!(c.starts_with("accept not recorded: ") && c.contains(why), "{text}: {c}");
    }
    // From an agent's session nothing is recorded, and while a proof job runs the typed accept waits.
    let c = prompt(&w, &w.lane_agent(), &format!("accept G1-S1 {}", &NEW[..12]));
    assert!(c.starts_with("Not recorded as an owner act"), "{c}");
    proof_job(&w, "20261101-4-proof-G1-S2", 0);
    let c = prompt(&w, &owner, &format!("accept G1-S1 {}", &NEW[..12]));
    assert!(
        c.starts_with("accept not recorded: a proof job is running")
            && c.ends_with("`caster baseline accept` in a terminal does not wait."),
        "{c}"
    );
    assert!(owner_acts(&w).is_empty(), "every refusal records nothing");
    // More digits tell the two commits apart: the full commit, lower case, with the prompt's provenance.
    proof_job(&w, "20261101-4-proof-G1-S2", 3600);
    let text = format!("Accept G1-S1 {}", NEW[..12].to_ascii_uppercase());
    assert_eq!(
        prompt(&w, &owner, &text),
        "Owner act recorded: accept of the candidate goldens G1-S1 rebaselines, at 9f8e7d6c."
    );
    let acts = owner_acts(&w);
    assert_eq!(acts.len(), 1);
    assert_eq!(
        (acts[0].act, acts[0].id.as_deref(), acts[0].sha.as_deref()),
        (ActKind::Accept, Some(ID), Some(NEW))
    );
    match &acts[0].provenance {
        Some(Provenance::UserPrompt(p)) => {
            assert_eq!(p.prompt_sha, caster_io::fsx::sha256_hex(text.as_bytes()));
        }
        other => panic!("not a user-prompt provenance: {other:?}"),
    }
    // A sentence with the word is no act, nor are fewer than 8 digits: the model reads them.
    for text in [
        "accept the new look for G1-S1",
        "accept the face",
        "accept G1-S1 9f8e7d6",
    ] {
        assert_eq!(prompt(&w, &owner, text), "", "{text}");
    }
}
