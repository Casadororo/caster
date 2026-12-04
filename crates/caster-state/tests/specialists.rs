//! The specialists' reads (docs/design/specialists.md §9.3): `specialist list` and `specialist show` give the
//! `[specialists]` blocks of the project's config, whether each directory and its parts exist, and the charter
//! track's slices with their stages; never a word of a directory's content. They are Read ops with no MCP tool.
//! The scheduling of their lanes (R-SPEC-05, specialists §9.4): a retired, held or paused specialist launches
//! nothing, and each launches at most its `max_parallel` lanes at once.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::engine::{EngineState, PausedSpecialist};
use caster_contracts::ledger::{ActKind, Event, LaneStarted, OwnerAct};
use caster_contracts::state::{ActionKind, Stage};
use caster_op::{Effect, Registry};
use common::{World, config};
use serde_json::{Value, json};

/// A fixture team (schema 2): the Head, whose directory is a file, and a paused specialist whose directory holds its
/// canon and its exam (and a file named like a part), with two charter slices and one production slice planned.
fn team_world() -> World {
    let team = r#"[specialists.head]
name = "Lead"
slices = ["CORE*"]
charter = "CORE0"
owns = ["src/core/**"]

[specialists.alpha]
name = "Ana Maria"
scope = "The written guides."
slices = ["DOC*"]
charter = "DOC0"
owns = ["docs/**"]
lenses = ["clarity"]
paused = true

[specialists.alpha.models]
lane = "model-a"

[specialists.alpha.classes]
guide = { taste = true, paths = ["docs/guide/**"] }
page = { sample = 0.5, paths = ["docs/pages/**"] }
"#;
    let cfg = config(team).replacen("schema = 1", "schema = 2", 1);
    let repo = caster_testkit::FixtureRepo::new("main")
        .config(&cfg)
        .plan("DOC0", &["DOC0-S1", "DOC0-S2", "DOC1-S1"]);
    repo.write("specialists/alpha/canon/charter.md", &format!("{}\n", exam_line()));
    repo.write("specialists/alpha/proof/exam.toml", &format!("# {}\n", exam_line()));
    // A file where a directory belongs is no directory: the Head's has none, and `playbook` is not a part.
    repo.write("specialists/head", "not a directory\n");
    repo.write("specialists/alpha/playbook", "not a directory\n");
    World::new(repo)
}

/// A line of the fixture's canon and exam, which no read may show.
fn exam_line() -> String {
    format!("canon-{}-content", "fixture")
}

fn registry() -> Registry {
    let mut r = Registry::new();
    caster_state::register(&mut r);
    r
}

/// The data and the text of `op`, whose data must validate against the op's output schema.
fn run(w: &World, op: &str, input: Value) -> (Value, String) {
    let r = registry();
    let out = r.run_json(&w.ctx(), op, input).expect(op);
    let schema = (r.get(op).expect(op).output_schema)().to_value();
    let validator = jsonschema::validator_for(&schema).expect("the output schema compiles");
    let errors: Vec<String> = validator.iter_errors(&out.json).map(|e| e.to_string()).collect();
    assert!(
        errors.is_empty(),
        "{op}: {errors:?}
{}",
        out.json
    );
    (out.json, out.text)
}

#[test]
fn specialist_list_reads_fixture_project() {
    let w = team_world();
    let (data, text) = run(&w, "specialist.list", json!({}));
    assert_eq!(
        data,
        json!({"specialists": [
            {
                "id": "alpha", "name": "Ana Maria", "scope": "The written guides.", "charter": "DOC0",
                "owns": ["docs/**"], "classes": ["guide", "page"], "models": {"lane": "model-a"},
                "paused": true, "directory": true
            },
            {
                "id": "head", "name": "Lead", "scope": "", "charter": "CORE0", "owns": ["src/core/**"],
                "classes": [], "models": {}, "paused": false, "directory": false
            }
        ]})
    );
    assert_eq!(
        text,
        "alpha        Ana Maria: charter DOC0; owns docs/**; classes guide page; paused\n\
         head         Lead: charter CORE0; owns src/core/**; no directory\n"
    );
    assert!(!text.contains(&exam_line()) && !data.to_string().contains(&exam_line()));

    // A project with no specialists lists none.
    let empty = World::new(common::repo());
    let (data, text) = run(&empty, "specialist.list", json!({}));
    assert_eq!(data, json!({"specialists": []}));
    assert_eq!(text, "No specialists.\n");
}

#[test]
fn specialist_show_reads_block_directory_and_charter_slices() {
    let w = team_world();
    // By ID or by display name, folded as `request` folds it.
    let (data, text) = run(&w, "specialist.show", json!({"id": "alpha"}));
    assert_eq!(run(&w, "specialist.show", json!({"id": "ana maria"})).0, data);
    assert_eq!(data["row"]["id"], "alpha");
    assert_eq!(data["path"], "specialists/alpha");
    assert_eq!(data["parts"], json!(["canon", "proof"]));
    assert_eq!(data["config"]["classes"]["page"]["sample"], 0.5);
    assert_eq!(data["config"]["lenses"], json!(["clarity"]));
    let charter: Vec<(&str, &str)> = data["charter_slices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r["stage"].as_str().unwrap()))
        .collect();
    assert_eq!(charter, [("DOC0-S1", "planned"), ("DOC0-S2", "planned")]);
    assert!(!data.to_string().contains(&exam_line()), "{data}");
    for line in [
        "alpha (Ana Maria) [paused]",
        "  scope: The written guides.",
        "  charter: DOC0",
        "  slices: DOC*",
        "  class guide: taste; docs/guide/**",
        "  class page: sample 0.5; docs/pages/**",
        "  models: lane=model-a",
        "  directory: specialists/alpha (canon proof)",
        "  charter slices:",
    ] {
        assert!(text.lines().any(|l| l == line), "{line:?} in:\n{text}");
    }
    assert!(!text.contains(&exam_line()), "{text}");

    let (data, text) = run(&w, "specialist.show", json!({"id": "head"}));
    assert_eq!(data["parts"], json!([]));
    assert_eq!(data["charter_slices"], json!([]));
    assert!(text.contains("  directory: specialists/head (missing)"), "{text}");
}

#[test]
fn specialist_show_unknown_id_is_not_found() {
    let w = team_world();
    for id in ["gamma", "Lead2", "../alpha"] {
        let err = registry()
            .run_json(&w.ctx(), "specialist.show", json!({"id": id}))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "{id}: {err}");
        assert!(err.message.contains("caster specialist list"), "{err}");
    }
    let err = registry()
        .run_json(&w.ctx(), "specialist.show", json!({"id": " "}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{err}");
    // The Head is a specialist only where the config declares it.
    let empty = World::new(common::repo());
    let err = registry()
        .run_json(&empty.ctx(), "specialist.show", json!({"id": "head"}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
}

#[test]
fn specialist_reads_are_read_ops_with_no_mcp_tool() {
    let r = registry();
    for name in ["specialist.list", "specialist.show"] {
        let e = r.get(name).unwrap_or_else(|| panic!("{name} is registered"));
        assert_eq!(e.effect, Effect::Read, "{name}");
        assert!(e.mcp.is_none(), "{name}");
    }
}

#[test]
fn engine_status_lists_specialist_names_for_the_app() {
    let w = team_world();
    let ctx = w.ctx();
    let status = caster_state::engine::status(ctx.project().unwrap(), &ctx.env, 10);
    let seen: Vec<(&str, &str, &str)> = status
        .specialists
        .iter()
        .map(|l| (l.id.as_str(), l.name.as_str(), l.scope.as_str()))
        .collect();
    assert_eq!(
        seen,
        [("alpha", "Ana Maria", "The written guides."), ("head", "Lead", "")]
    );
}

// ----- specialists that start nothing, and each one's cap (R-SPEC-05, specialists §9.4) -----

/// A team (schema 2): the Head on `CORE`, `alpha` (`Ana Maria`) on `DOC` and `beta` (`Bruno`) on `UI`, the blocks
/// of `alpha` and `beta` ending with `alpha_extra` and `beta_extra`; `CORE1-S1`, `DOC1-S1` to `DOC1-S3` and `UI1-S1`
/// planned and briefed.
fn stop_world(alpha_extra: &str, beta_extra: &str) -> World {
    let team = format!(
        "[specialists.head]\nname = \"Lead\"\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
         [specialists.alpha]\nname = \"Ana Maria\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\n{alpha_extra}\n\
         [specialists.beta]\nname = \"Bruno\"\nslices = [\"UI*\"]\ncharter = \"UI0\"\n{beta_extra}"
    );
    let ids = ["CORE1-S1", "DOC1-S1", "DOC1-S2", "DOC1-S3", "UI1-S1"];
    let mut repo = caster_testkit::FixtureRepo::new("main")
        .config(&config(&team).replacen("schema = 1", "schema = 2", 1))
        .plan("CORE1", &ids);
    for id in ids {
        repo = repo.brief(id);
    }
    World::new(repo)
}

/// The slices `next` proposes to launch, sorted.
fn launched(w: &World) -> Vec<String> {
    let mut ids: Vec<String> = caster_state::next(&w.ctx(), 100)
        .expect("next")
        .into_iter()
        .filter(|a| a.kind == ActionKind::Launch)
        .filter_map(|a| a.id)
        .collect();
    ids.sort();
    ids
}

/// The specialists the engine's tick reads as starting nothing.
fn stopped(w: &World) -> Vec<String> {
    caster_state::tick_view(&w.ctx())
        .expect("tick view")
        .paused_specialists
        .into_keys()
        .collect()
}

/// An owner act of one specialist.
fn specialist_act(kind: ActKind, id: &str) -> OwnerAct {
    let mut a = World::act(kind);
    a.specialist = Some(id.into());
    a
}

/// A lane of `id` started and not reported: its slice is building.
fn lane_started(w: &World, id: &str) {
    let mut s = LaneStarted::default();
    s.id = Some(id.into());
    s.agent_id = format!("agent-{id}");
    s.agent_type = "caster:lane".into();
    s.branch = caster_testkit::lane_branch(id);
    w.event(-5, Event::LaneStarted(s));
}

/// R-SPEC-05: a specialist retired in the trusted config, paused by the engine (`state.json`) or held by the owner
/// starts nothing; the Head and the other specialists go on. The three sources are read in one place, which `next`
/// and the engine's tick both use.
#[test]
fn paused_specialist_launches_nothing() {
    let w = stop_world("", "");
    assert_eq!(
        launched(&w),
        ["CORE1-S1", "DOC1-S1", "UI1-S1"],
        "nothing stops: one lane each"
    );
    assert!(stopped(&w).is_empty());

    // Retired in the trusted config.
    let w = stop_world("", "paused = true\n");
    assert_eq!(launched(&w), ["CORE1-S1", "DOC1-S1"]);
    assert_eq!(stopped(&w), ["beta"]);

    // Paused by the engine: a contract nonce not echoed (specialists §9.2), kept in `state.json`.
    let w = stop_world("", "");
    let mut pause = PausedSpecialist::default();
    pause.specialist = "alpha".into();
    pause.step = "20260101-0001-build-DOC1-S9".into();
    pause.question = Some(3);
    let mut state = EngineState::default();
    state.paused_specialists = vec![pause];
    let path = caster_state::engine::state_path(&w.ops);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    caster_io::opsfs::write_json(&path, &state).unwrap();
    assert_eq!(launched(&w), ["CORE1-S1", "UI1-S1"]);
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.paused_specialists["alpha"].contains("answer Q3"), "{view:#?}");

    // Held by the owner.
    let w = stop_world("", "");
    w.owner_act(-5, specialist_act(ActKind::Hold, "alpha"));
    assert_eq!(launched(&w), ["CORE1-S1", "UI1-S1"]);
    assert_eq!(stopped(&w), ["alpha"]);
    // An act without a provenance is no hold.
    let w = stop_world("", "");
    w.event(-5, Event::OwnerAct(specialist_act(ActKind::Hold, "alpha")));
    assert_eq!(launched(&w), ["CORE1-S1", "DOC1-S1", "UI1-S1"]);
}

/// R-SPEC-05: `caster hold <name>` holds one specialist, by ID or display name, until `caster go <name>`; the hold
/// on all work and its go neither lift it nor are lifted by it, and a name no specialist has is refused, never
/// recorded as a reason.
#[test]
fn held_specialist_launches_nothing_until_go() {
    let w = stop_world("", "");
    let r = registry();
    let acts = |w: &World| {
        w.ledger()
            .into_iter()
            .filter(|l| matches!(l.event, Event::OwnerAct(_)))
            .count()
    };
    for name in ["waiting for CI", "gamma"] {
        let err = r.run_json(&w.ctx(), "hold", json!({"specialist": name})).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "{name}: {err}");
        assert!(err.message.contains("--reason"), "{err}");
    }
    assert_eq!(acts(&w), 0, "nothing recorded");

    let (data, text) = run(&w, "hold", json!({"specialist": "ana maria", "reason": "off track"}));
    assert_eq!(
        (&data["act"]["act"], &data["act"]["specialist"], &data["act"]["reason"]),
        (&json!("hold"), &json!("alpha"), &json!("off track"))
    );
    assert!(text.starts_with("act hold alpha off track (tty) recorded"), "{text}");
    assert_eq!(launched(&w), ["CORE1-S1", "UI1-S1"]);
    let (state, text) = run(&w, "owner.state", json!({}));
    assert_eq!(state["hold"]["active"], false);
    assert_eq!(state["held"][0]["specialist"], "alpha");
    assert_eq!(state["held"][0]["reason"], "off track");
    assert!(text.contains("\nheld specialist: alpha since "), "{text}");

    // The hold on all work, and its go, leave alpha held.
    run(&w, "hold", json!({}));
    assert!(launched(&w).is_empty());
    run(&w, "go", json!({}));
    assert_eq!(launched(&w), ["CORE1-S1", "UI1-S1"]);

    // Alpha's go leaves a hold on all work as it is.
    run(&w, "hold", json!({}));
    let (data, _) = run(&w, "go", json!({"specialist": "alpha"}));
    assert_eq!(data["act"]["specialist"], "alpha");
    let (state, _) = run(&w, "owner.state", json!({}));
    assert_eq!(state["hold"]["active"], true);
    assert!(state.get("held").is_none(), "{state}");
    assert!(launched(&w).is_empty());
    run(&w, "go", json!({}));
    assert_eq!(launched(&w), ["CORE1-S1", "DOC1-S1", "UI1-S1"]);

    // A go names a specialist or a request, not both.
    let err = r
        .run_json(&w.ctx(), "go", json!({"specialist": "alpha", "request": "R1"}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage, "{err}");
}

/// R-SPEC-05 beyond launches: `next` offers no review and no brief of a held specialist's slices (an interactive
/// orchestrator would start their agents), while the Head's stay and alpha's come back with its go.
#[test]
fn held_specialist_gets_no_review_or_brief_from_next() {
    let team = "[specialists.head]\nname = \"Lead\"\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
                [specialists.alpha]\nname = \"Ana Maria\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\n";
    let repo = caster_testkit::FixtureRepo::new("main")
        .config(&config(team).replacen("schema = 1", "schema = 2", 1))
        .plan("CORE1", &["CORE1-S1", "DOC1-S1", "DOC1-S2"])
        .brief("DOC1-S1")
        .lane("DOC1-S1", &[("docs/one.txt", "one\n")]);
    let w = World::new(repo);
    let head = w.repo.lane_head("DOC1-S1").unwrap().to_string();
    w.gate_pass(&head);
    let actions = |w: &World| -> Vec<(ActionKind, String)> {
        let mut v: Vec<(ActionKind, String)> = caster_state::next(&w.ctx(), 100)
            .expect("next")
            .into_iter()
            .filter(|a| matches!(a.kind, ActionKind::Review | ActionKind::Brief))
            .map(|a| (a.kind, a.id.unwrap_or_default()))
            .collect();
        v.sort_by(|a, b| a.1.cmp(&b.1));
        v
    };
    let all = vec![
        (ActionKind::Brief, "CORE1-S1".to_string()),
        (ActionKind::Review, "DOC1-S1".to_string()),
        (ActionKind::Brief, "DOC1-S2".to_string()),
    ];
    assert_eq!(actions(&w), all);
    run(&w, "hold", json!({"specialist": "alpha"}));
    assert_eq!(actions(&w), [(ActionKind::Brief, "CORE1-S1".to_string())]);
    run(&w, "go", json!({"specialist": "Ana Maria"}));
    assert_eq!(actions(&w), all);
}

/// Specialists §9.4: each specialist runs at most its `max_parallel` lanes at once (one by default), a lane at work
/// counting whoever started it, beside `[lane] max_parallel` for all; the Head and the other specialists launch
/// beside it.
#[test]
fn specialist_max_parallel_caps_its_launches() {
    let w = stop_world("max_parallel = 2\n", "");
    assert_eq!(launched(&w), ["CORE1-S1", "DOC1-S1", "DOC1-S2", "UI1-S1"]);
    lane_started(&w, "DOC1-S1");
    assert_eq!(w.stage("DOC1-S1"), Stage::Building);
    assert_eq!(
        launched(&w),
        ["CORE1-S1", "DOC1-S2", "UI1-S1"],
        "one more of alpha's, at its cap"
    );

    // The default cap is one lane.
    let w = stop_world("", "");
    lane_started(&w, "DOC1-S2");
    assert_eq!(launched(&w), ["CORE1-S1", "UI1-S1"]);
}
