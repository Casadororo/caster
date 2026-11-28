//! The specialists' reads (docs/design/specialists.md §9.3): `specialist list` and `specialist show` give the
//! `[specialists]` blocks of the project's config, whether each directory and its parts exist, and the charter
//! track's slices with their stages; never a word of a directory's content. They are Read ops with no MCP tool.

mod common;

use caster_contracts::ErrorCode;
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
