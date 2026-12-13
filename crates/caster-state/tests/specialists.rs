//! The specialists' reads (docs/design/specialists.md §9.3): `specialist list` and `specialist show` give the
//! `[specialists]` blocks of the project's config, whether each directory and its parts exist, and the charter
//! track's slices with their stages; never a word of a directory's content. They are Read ops with no MCP tool.
//! The scheduling of their lanes (R-SPEC-05, specialists §9.4): a retired, held or paused specialist launches
//! nothing, and each launches at most its `max_parallel` lanes at once. The proof reads (SP15.d, specialists §7.4,
//! §9.3): `proof show` lists a slice's receipts that count, and `evidence file` reads one evidence file only through
//! a counted receipt's run and its manifest.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::engine::{EngineState, PausedSpecialist, StepKind, StepProof, StepRecord, StepState};
use caster_contracts::ledger::{ActKind, Event, LaneStarted, OwnerAct};
use caster_contracts::proof::{EvidenceFile, EvidenceManifest, ItemResult, Receipt, ReceiptItem, ReceiptLabel};
use caster_contracts::state::{ActionKind, Stage};
use caster_op::{Effect, Registry};
use common::{World, config};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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
    for name in ["specialist.list", "specialist.show", "proof.show", "evidence.file"] {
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

// ----- the proof reads (SP15.d, specialists §7.4, §9.3)

/// The slice whose receipts the proof reads list.
const PROVED: &str = "G1-S1";

/// Two commits a proof ran on (`subject`), which no read resolves: only their digits name them.
fn subject(n: u8) -> String {
    format!("{n}{n}{n}{n}{n}{n}{n}{n}{}", "ab".repeat(16))
}

/// A planned, briefed and built slice [`PROVED`], and an exam at the integration head whose item `alpha.check`
/// passes at a `score` of at most 1.
fn proof_world() -> World {
    let repo = common::repo()
        .plan("G1", &[PROVED])
        .brief(PROVED)
        .lane(PROVED, &[("src/g1-s1.txt", "one line\n")]);
    repo.write(
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/check.sh\"\n\
         args = \"{out}\"\naffected_by = [\"src/**\"]\n\n[items.\"alpha.check\".threshold.score]\nvalue = 1.0\n\
         direction = \"lower_is_tighter\"\n",
    );
    repo.git(&["add", "--", "specialists"]);
    repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam\n\nCaster-Stage: owner",
    ]);
    World::new(repo)
}

/// A run of a receipt of [`PROVED`] whose evidence directory is `evidence`.
fn proof_run(item: &str, value: f64, result: ItemResult, evidence: &str) -> ReceiptItem {
    let mut it = ReceiptItem::default();
    it.item = item.into();
    it.value = Some(value);
    it.result = result;
    it.evidence = evidence.into();
    it
}

/// A receipt of [`PROVED`] by `step`, measured on the fixture's lane head and integration head, on commit
/// `subject`.
fn proof_receipt(w: &World, step: &str, subject: &str, label: ReceiptLabel, items: Vec<ReceiptItem>) -> Receipt {
    let mut r = Receipt::default();
    r.id = PROVED.into();
    r.step = step.into();
    r.lane_head = w.repo.lane_head(PROVED).unwrap().to_string();
    r.integration = w.repo.head();
    r.subject = subject.into();
    r.label = label;
    r.items = items;
    r
}

/// What the engine's proof step leaves for `receipt`: its done step record holding the pair and the line's digest,
/// and the `proof.ran` line, `minutes` after the test clock's epoch.
fn recorded(w: &World, minutes: i64, receipt: &Receipt) {
    let mut pair = StepProof::default();
    pair.lane_head = receipt.lane_head.clone();
    pair.integration = receipt.integration.clone();
    pair.receipt = caster_state::proof::receipt_digest(receipt);
    let mut rec = StepRecord::default();
    rec.step = receipt.step.clone();
    rec.kind = StepKind::Proof;
    rec.slice = Some(receipt.id.clone());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    let path = caster_state::engine::step_path(&w.ops, &rec.step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    w.event(minutes, Event::ProofRan(receipt.clone()));
}

/// Writes the evidence of `receipt`'s run `run` (its first item) at `dir`, as the engine's worker does: each file,
/// and `manifest.json` listing them with their hashes. The directory.
fn kept(dir: &Path, receipt: &Receipt, files: &[(&str, &[u8])]) -> PathBuf {
    let mut m = EvidenceManifest::default();
    m.id = receipt.id.clone();
    m.step = receipt.step.clone();
    m.subject = receipt.subject.clone();
    m.item = receipt.items[0].item.clone();
    m.args = receipt.items[0].args.clone();
    for (path, data) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, data).unwrap();
        let mut f = EvidenceFile::default();
        f.path = (*path).to_string();
        f.sha256 = caster_io::fsx::sha256_hex(data);
        f.bytes = data.len() as u64;
        m.bytes += f.bytes;
        m.files.push(f);
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    dir.to_path_buf()
}

/// The run directory of `receipt`'s run `run` under the fixture's ops dir.
fn run_path(w: &World, receipt: &Receipt, run: &str) -> PathBuf {
    w.ops.join("evidence").join(PROVED).join(&receipt.subject).join(run)
}

/// The error `evidence file` gives for `file` of `run` at the commit digits `sha`.
fn evidence_refusal(w: &World, sha: &str, run: &str, file: &str) -> caster_contracts::CasterError {
    registry()
        .run_json(
            &w.ctx(),
            "evidence.file",
            json!({"id": PROVED, "sha": sha, "run": run, "file": file}),
        )
        .expect_err(file)
}

/// A link at `link` to the directory `target`: a symbolic link, or on Windows without the right to make one a
/// junction, which needs none. Whether one was made (on Windows one must be).
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(target, link).is_ok()
        || std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .output()
            .is_ok_and(|o| o.status.success());
    #[cfg(windows)]
    assert!(linked, "neither a symbolic link nor a junction could be made");
    linked
}

/// Removes the link itself, never what it points to.
fn remove_link(link: &Path) {
    let _ = std::fs::remove_file(link).or_else(|_| std::fs::remove_dir(link));
}

/// SP15.d (specialists §9.3): `proof show` lists the slice's receipts that count, newest first, each run with its
/// result, value, the threshold of the exam at the receipt's integration head and its evidence directory; a line
/// with no done step record holding its digest is not listed.
#[test]
fn proof_show_lists_receipts_newest_first() {
    let w = proof_world();
    let a = subject(1);
    let b = subject(2);
    let mut failing = proof_run(
        "alpha.check",
        2.0,
        ItemResult::Fail,
        &format!("evidence/{PROVED}/{a}/alpha.check"),
    );
    failing.note = "score 2, at most 1".into();
    // A run the exam no longer defines has no threshold, and one whose evidence is not the engine's path no run.
    let gone = proof_run(
        "alpha.gone",
        1.0,
        ItemResult::Missing,
        &format!("evidence/G1-S2/{a}/alpha.gone"),
    );
    let older = proof_receipt(
        &w,
        "20260101-0001-proof-G1-S1",
        &a,
        ReceiptLabel::Failed,
        vec![failing, gone],
    );
    recorded(&w, 1, &older);
    let mut passing = proof_run(
        "alpha.check",
        0.5,
        ItemResult::Pass,
        &format!("evidence/{PROVED}/{b}/alpha.check"),
    );
    passing.args.insert("scene".into(), "intro".into());
    let newer = proof_receipt(&w, "20260101-0002-proof-G1-S1", &b, ReceiptLabel::Passed, vec![passing]);
    recorded(&w, 2, &newer);
    // A line appended under the newer step's name with other content counts for nothing.
    let mut forged = newer.clone();
    forged.items[0].value = Some(0.1);
    w.event(3, Event::ProofRan(forged));

    let (data, text) = run(&w, "proof.show", json!({"id": PROVED}));
    assert_eq!(data["id"], PROVED);
    let receipts = data["receipts"].as_array().unwrap();
    let steps: Vec<&str> = receipts.iter().map(|r| r["step"].as_str().unwrap()).collect();
    assert_eq!(steps, [newer.step.as_str(), older.step.as_str()], "{data:#}");
    assert_eq!(receipts[0]["label"], "passed");
    assert_eq!(receipts[0]["subject"], b.as_str());
    assert_eq!(receipts[0]["integration"], w.repo.head().as_str());
    assert_eq!(
        receipts[0]["items"][0],
        json!({"item": "alpha.check", "args": {"scene": "intro"}, "result": "pass", "value": 0.5,
               "threshold": "score at most 1", "run": "alpha.check"})
    );
    assert_eq!(
        receipts[1]["items"][0],
        json!({"item": "alpha.check", "args": {}, "result": "fail", "value": 2.0, "threshold": "score at most 1",
               "run": "alpha.check", "note": "score 2, at most 1"})
    );
    assert_eq!(
        receipts[1]["items"][1],
        json!({"item": "alpha.gone", "args": {}, "result": "missing", "value": 1.0})
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "G1-S1: 2 proof receipts, newest first", "{text}");
    assert!(
        lines[1].starts_with("passed ") && lines[1].contains(&format!("commit {}", &b[..8])),
        "{text}"
    );
    assert_eq!(
        lines[2],
        "  pass      alpha.check scene=intro = 0.5 (score at most 1) [run alpha.check]"
    );
    assert_eq!(
        lines[4],
        "  fail      alpha.check = 2 (score at most 1) [run alpha.check]: score 2, at most 1"
    );

    // A known slice with no receipt lists none; an unknown one is not found.
    let empty = proof_world();
    let (data, text) = run(&empty, "proof.show", json!({"id": PROVED}));
    assert_eq!(data, json!({"id": PROVED, "receipts": []}));
    assert_eq!(text, "G1-S1: no proof receipt\n");
    let err = registry()
        .run_json(&w.ctx(), "proof.show", json!({"id": "G9-S9"}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
}

/// SP15.d (specialists §7.4, §9.3): `evidence file` reads a file only by its run's manifest entry, from the
/// evidence directory a counted receipt's run names, and checks it against the manifest's hash; a name the
/// manifest does not list (a stray file of the directory, the manifest itself, another spelling) is not found, and
/// digits or a run no counted receipt has are not either.
#[test]
fn evidence_file_refuses_name_outside_manifest() {
    let w = proof_world();
    let a = subject(1);
    let r = proof_receipt(
        &w,
        "20260101-0001-proof-G1-S1",
        &a,
        ReceiptLabel::Passed,
        vec![proof_run(
            "alpha.check",
            0.5,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{a}/alpha.check"),
        )],
    );
    recorded(&w, 1, &r);
    let dir = kept(
        &run_path(&w, &r, "alpha.check"),
        &r,
        &[("shot.txt", b"frame one\n"), ("frames/f1.bin", &[0, 159, 255])],
    );
    std::fs::write(dir.join("stray.txt"), "not in the manifest\n").unwrap();

    // By the commit's first 8 digits or all of them.
    let (data, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "alpha.check", "file": "shot.txt"}),
    );
    assert_eq!(
        data,
        json!({"id": PROVED, "subject": a.as_str(), "run": "alpha.check", "item": "alpha.check",
               "path": "shot.txt", "sha256": caster_io::fsx::sha256_hex(b"frame one\n"), "bytes": 10,
               "content_base64": "ZnJhbWUgb25lCg=="})
    );
    assert_eq!(text, "frame one\n");
    let (data, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": a.to_uppercase(), "run": "alpha.check", "file": "frames/f1.bin"}),
    );
    assert_eq!(data["content_base64"], "AJ//");
    assert!(
        text.contains("frames/f1.bin: 3 bytes") && text.contains("not text"),
        "{text}"
    );

    for file in [
        "stray.txt",
        "manifest.json",
        "./shot.txt",
        "frames\\f1.bin",
        "SHOT.TXT",
        "../alpha.check/shot.txt",
        "",
    ] {
        let err = evidence_refusal(&w, &a, "alpha.check", file);
        assert_eq!(err.code, ErrorCode::NotFound, "{file:?}: {err}");
    }
    // Digits no counted receipt measured, a run it does not have, or a commit's digits that are not one.
    let err = evidence_refusal(&w, &subject(3)[..8], "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    let err = evidence_refusal(&w, &a, "alpha.other", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    for sha in ["1111111", "1111111z", "--all"] {
        let err = evidence_refusal(&w, sha, "alpha.check", "shot.txt");
        assert_eq!(err.code, ErrorCode::Usage, "{sha}: {err}");
    }
    // Evidence whose receipt does not count (no step record holds it) is not read.
    let b = subject(2);
    let unbacked = proof_receipt(
        &w,
        "20260101-0002-proof-G1-S1",
        &b,
        ReceiptLabel::Passed,
        vec![proof_run(
            "alpha.check",
            0.5,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{b}/alpha.check"),
        )],
    );
    w.event(2, Event::ProofRan(unbacked.clone()));
    kept(
        &run_path(&w, &unbacked, "alpha.check"),
        &unbacked,
        &[("shot.txt", b"frame one\n")],
    );
    let err = evidence_refusal(&w, &b, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");

    // A file changed since the engine hashed it is refused.
    std::fs::write(dir.join("shot.txt"), "frame two\n").unwrap();
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
}

/// SP15.d (specialists §7.4): `evidence file`'s path checks are its whole safety. A link or reparse point on the way
/// (inside the run's directory, or the run's directory itself), a manifest path that leaves the directory, and a
/// manifest another step wrote are refused, whatever the manifest says of their hashes.
#[test]
fn evidence_file_refuses_links_and_paths_out_of_the_bundle() {
    let w = proof_world();
    let a = subject(1);
    let r = proof_receipt(
        &w,
        "20260101-0001-proof-G1-S1",
        &a,
        ReceiptLabel::Passed,
        vec![proof_run(
            "alpha.check",
            0.5,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{a}/alpha.check"),
        )],
    );
    recorded(&w, 1, &r);
    let secret = b"outside the bundle\n";
    let outside = w.repo.scratch().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("x.txt"), secret).unwrap();

    // A directory of the run that is a link: the manifest lists the file behind it with its true hash.
    let dir = run_path(&w, &r, "alpha.check");
    std::fs::create_dir_all(&dir).unwrap();
    kept(&dir, &r, &[]);
    // The receipt's own manifest, listing `path` with the true hash of the file outside.
    let listing = |path: &str| {
        let mut m: EvidenceManifest =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let mut f = EvidenceFile::default();
        f.path = path.into();
        f.sha256 = caster_io::fsx::sha256_hex(secret);
        f.bytes = secret.len() as u64;
        m.files = vec![f];
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    };
    let inner = dir.join("linked");
    if link_dir(&outside, &inner) {
        listing("linked/x.txt");
        let err = evidence_refusal(&w, &a, "alpha.check", "linked/x.txt");
        assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
        assert!(err.message.contains("link"), "{err}");
        remove_link(&inner);
    }

    // A manifest path that climbs out of the run's directory.
    std::fs::write(dir.parent().unwrap().join("escape.txt"), secret).unwrap();
    listing("../escape.txt");
    let err = evidence_refusal(&w, &a, "alpha.check", "../escape.txt");
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");

    // A manifest another step wrote for the run, with the file it lists in place.
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let mut other = r.clone();
    other.step = "20260101-0009-proof-G1-S1".into();
    kept(&dir, &other, &[("shot.txt", b"frame one\n")]);
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
    assert!(err.message.contains("is not the one step"), "{err}");

    // The run's directory itself a link to a bundle kept elsewhere, the receipt's own manifest in it.
    std::fs::remove_dir_all(&dir).unwrap();
    let elsewhere = w.repo.scratch().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    kept(&elsewhere, &r, &[("shot.txt", b"frame one\n")]);
    if link_dir(&elsewhere, &dir) {
        let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
        assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
        assert!(err.message.contains("link"), "{err}");
        remove_link(&dir);
    }
    // The same bundle in place reads.
    kept(&dir, &r, &[("shot.txt", b"frame one\n")]);
    let (data, _) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "alpha.check", "file": "shot.txt"}),
    );
    assert_eq!(data["bytes"], 10);

    // A manifest whose values are not the receipt's run's, or whose files were over the cap and not kept.
    let rewrite = |edit: &dyn Fn(&mut EvidenceManifest)| {
        let path = dir.join("manifest.json");
        let mut m: EvidenceManifest = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut m);
        std::fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
    };
    rewrite(&|m| {
        m.args.insert("scene".into(), "other".into());
    });
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
    rewrite(&|m| {
        m.args.clear();
        m.over_cap = true;
    });
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    assert!(err.message.contains("over the evidence cap"), "{err}");
    // A listed file that is gone, or a bundle removed, is not found rather than refused.
    rewrite(&|m| m.over_cap = false);
    std::fs::remove_file(dir.join("shot.txt")).unwrap();
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
    let err = evidence_refusal(&w, &a, "alpha.check", "shot.txt");
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
}

/// SP15.e (specialists §7.4): what the app's evidence viewer reads. `proof show` lists each run's manifest files,
/// over-cap runs, and each receipt's goldens (the rubric's at its integration head, with the rubric item and its
/// question); `evidence file` reads a golden by the run `golden` and its exact repository path, from git at that
/// head, never from the work tree; a path the rubric does not name, a run's file asked as a golden, and another
/// spelling are not found. A slice whose class is a taste class reads `taste`.
#[test]
fn evidence_file_serves_rubric_goldens_from_the_integration_head() {
    let w = proof_world();
    w.repo.write(
        "specialists/alpha/proof/rubric.toml",
        "[[item]]\nid = \"alpha.check\"\nquestion = \"Is the outline visible on the dark floor?\"\nseverity = \"must\"\n\
         golden = \"golden/g1.txt\"\n",
    );
    w.repo.write("specialists/alpha/proof/golden/g1.txt", "golden one\n");
    w.repo
        .write("specialists/alpha/proof/golden/other.txt", "named by no rubric item\n");
    w.repo.git(&["add", "--", "specialists"]);
    w.repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-02: alpha's rubric\n\nCaster-Stage: owner",
    ]);
    let a = subject(1);
    let mut capped = proof_run(
        "alpha.check",
        3.0,
        ItemResult::Fail,
        &format!("evidence/{PROVED}/{a}/alpha.check@scene=far"),
    );
    capped.args.insert("scene".into(), "far".into());
    let r = proof_receipt(
        &w,
        "20260101-0001-proof-G1-S1",
        &a,
        ReceiptLabel::Failed,
        vec![
            proof_run(
                "alpha.check",
                0.5,
                ItemResult::Pass,
                &format!("evidence/{PROVED}/{a}/alpha.check"),
            ),
            capped,
        ],
    );
    recorded(&w, 1, &r);
    kept(&run_path(&w, &r, "alpha.check"), &r, &[("shot.txt", b"frame one\n")]);
    let far = run_path(&w, &r, "alpha.check@scene=far");
    std::fs::create_dir_all(&far).unwrap();
    let mut over = r.clone();
    over.items.remove(0);
    kept(&far, &over, &[]);
    let path = far.join("manifest.json");
    let mut m: EvidenceManifest = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    m.over_cap = true;
    let mut f = EvidenceFile::default();
    f.path = "big.bin".into();
    f.sha256 = "ab".repeat(32);
    f.bytes = 1 << 30;
    m.files = vec![f];
    std::fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();

    let (data, text) = run(&w, "proof.show", json!({"id": PROVED}));
    assert!(data.get("taste").is_none(), "no class, no taste: {data:#}");
    let receipt = &data["receipts"][0];
    assert_eq!(
        receipt["items"][0]["files"],
        json!([{"path": "shot.txt", "sha256": caster_io::fsx::sha256_hex(b"frame one\n"), "bytes": 10}])
    );
    assert_eq!(receipt["items"][1]["over_cap"], true, "{receipt:#}");
    assert_eq!(receipt["items"][1]["files"][0]["path"], "big.bin");
    assert_eq!(
        receipt["goldens"],
        json!([{"item": "alpha.check", "question": "Is the outline visible on the dark floor?",
                "path": "specialists/alpha/proof/golden/g1.txt"}])
    );
    assert!(text.contains("[run alpha.check, 1 file]"), "{text}");
    assert!(text.contains("[run alpha.check@scene=far, over the cap]"), "{text}");
    assert!(
        text.contains("  golden    alpha.check specialists/alpha/proof/golden/g1.txt\n"),
        "{text}"
    );

    // From git at the receipt's integration head: the work tree's copy is not what is read.
    w.repo
        .write("specialists/alpha/proof/golden/g1.txt", "changed in the work tree\n");
    let golden = "specialists/alpha/proof/golden/g1.txt";
    let (data, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "golden", "file": golden}),
    );
    assert_eq!(text, "golden one\n");
    assert_eq!(data["run"], "golden");
    assert_eq!(data["item"], "alpha.check");
    assert_eq!(data["path"], golden);
    assert_eq!(data["subject"], a.as_str());
    assert_eq!(data["sha256"], caster_io::fsx::sha256_hex(b"golden one\n"));
    assert_eq!(data["bytes"], 11);
    for file in [
        "specialists/alpha/proof/golden/other.txt",
        "golden/g1.txt",
        "./specialists/alpha/proof/golden/g1.txt",
        "specialists/alpha/proof/rubric.toml",
        "shot.txt",
    ] {
        let err = evidence_refusal(&w, &a, "golden", file);
        assert_eq!(err.code, ErrorCode::NotFound, "{file:?}: {err}");
    }
    // A golden is never a run's file.
    let err = evidence_refusal(&w, &a, "alpha.check", golden);
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");

    // A newer receipt of the same commit whose runs no rubric covers lists no golden; the older one's still reads.
    let newer = proof_receipt(
        &w,
        "20260101-0002-proof-G1-S1",
        &a,
        ReceiptLabel::Passed,
        vec![proof_run(
            "beta.check",
            0.5,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{a}/beta.check"),
        )],
    );
    recorded(&w, 2, &newer);
    let (data, _) = run(&w, "proof.show", json!({"id": PROVED}));
    assert_eq!(data["receipts"][0]["step"], "20260101-0002-proof-G1-S1", "{data:#}");
    assert!(data["receipts"][0].get("goldens").is_none(), "{data:#}");
    assert_eq!(data["receipts"][1]["goldens"][0]["path"], golden, "{data:#}");
    let (data, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "golden", "file": golden}),
    );
    assert_eq!(text, "golden one\n");
    assert_eq!(data["item"], "alpha.check");

    // A golden kept in Git LFS: read from the repository's store and hashed against its oid; one not fetched is not
    // found, and one whose bytes are not its oid's is refused.
    let image: Vec<u8> = (0u8..=255).collect();
    let oid = caster_io::fsx::sha256_hex(&image);
    w.repo.write(
        "specialists/alpha/proof/rubric.toml",
        "[[item]]\nid = \"alpha.check\"\nquestion = \"Is the outline visible on the dark floor?\"\nseverity = \"must\"\n\
         golden = \"golden/g1.txt\"\n\n[[item]]\nid = \"alpha.look\"\nquestion = \"Is it calm?\"\n\
         severity = \"should\"\ngolden = \"golden/look.png\"\n",
    );
    w.repo.write(
        "specialists/alpha/proof/golden/look.png",
        &format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {}\n",
            image.len()
        ),
    );
    w.repo.git(&[
        "add",
        "--",
        "specialists/alpha/proof/rubric.toml",
        "specialists/alpha/proof/golden/look.png",
    ]);
    w.repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-03: a look golden\n\nCaster-Stage: owner",
    ]);
    let b = subject(2);
    let looked = proof_receipt(
        &w,
        "20260101-0003-proof-G1-S1",
        &b,
        ReceiptLabel::Passed,
        vec![proof_run(
            "alpha.check",
            0.5,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{b}/alpha.check"),
        )],
    );
    recorded(&w, 3, &looked);
    let look = "specialists/alpha/proof/golden/look.png";
    let err = evidence_refusal(&w, &b, "golden", look);
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    assert!(err.message.contains("not fetched"), "{err}");
    let store = w.repo.root().join(".git/lfs/objects").join(&oid[..2]).join(&oid[2..4]);
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join(&oid), &image).unwrap();
    let (data, _) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &b[..8], "run": "golden", "file": look}),
    );
    assert_eq!(data["item"], "alpha.look");
    assert_eq!(data["sha256"], oid.as_str());
    assert_eq!(data["bytes"], 256);
    std::fs::write(store.join(&oid), &image[1..]).unwrap();
    let err = evidence_refusal(&w, &b, "golden", look);
    assert_eq!(err.code, ErrorCode::PolicyDenied, "{err}");
    assert!(err.message.contains("does not hash to its oid"), "{err}");

    // A slice planned in a taste class of its specialist reads `taste`.
    let team = "[specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
                [specialists.alpha]\nslices = [\"G*\"]\ncharter = \"G0\"\nowns = [\"src/g/**\"]\n\n\
                [specialists.alpha.classes]\nlook = { taste = true, paths = [\"src/g/**\"] }\n";
    let cfg = config(team).replacen("schema = 1", "schema = 2", 1);
    let repo = caster_testkit::FixtureRepo::new("main").config(&cfg).brief(PROVED);
    repo.write(
        "docs/process/plan.toml",
        &format!("[[slice]]\nid = \"{PROVED}\"\ntitle = \"Fixture slice {PROVED}\"\nclass = \"look\"\n"),
    );
    repo.git(&["add", "--", "docs/process/plan.toml"]);
    let tasted = World::new(repo.commit("Owner 2026-01-01: the plan", &[("Caster-Stage", "owner")]));
    let (data, _) = run(&tasted, "proof.show", json!({"id": PROVED}));
    assert_eq!(data["taste"], true, "{data:#}");
}

/// SP19.f (specialists §6.5): what the accept card reads. `proof show` marks a run in report mode (a candidate
/// golden) and lists, after the rubric goldens, every file of the item's current golden directory at the receipt's
/// integration head (`baseline`), and each judge's `from`; `evidence file golden` reads such a file from git there,
/// and nothing of another item's golden directory. A receipt with no run in report mode lists no baseline golden.
#[test]
fn proof_show_lists_the_golden_a_candidate_replaces() {
    let w = proof_world();
    w.repo.write(
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.shot\"]\nkind = \"producer\"\ntier = \"baseline\"\ninstrument = \"tools/proof/shot.sh\"\n\
         args = \"{out}\"\n\n[items.\"alpha.look\"]\nkind = \"judge\"\ntier = \"baseline\"\n\
         instrument = \"tools/proof/look.sh\"\nargs = \"{from} {out}\"\nfrom = \"alpha.shot\"\n\n\
         [items.\"alpha.look\".threshold.flip]\nvalue = 0.1\ndirection = \"lower_is_tighter\"\n",
    );
    w.repo
        .write("specialists/alpha/proof/golden/alpha.shot/frame.txt", "old frame\n");
    w.repo
        .write("specialists/alpha/proof/golden/alpha.shot/sub/side.txt", "old side\n");
    w.repo
        .write("specialists/alpha/proof/golden/alpha.look/map.txt", "another item's\n");
    w.repo.git(&["add", "--", "specialists"]);
    w.repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-02: alpha's goldens\n\nCaster-Stage: owner",
    ]);
    let a = subject(1);
    let mut shot = proof_run(
        "alpha.shot",
        0.0,
        ItemResult::Pass,
        &format!("evidence/{PROVED}/{a}/alpha.shot"),
    );
    shot.value = None;
    shot.report = true;
    let look = proof_run(
        "alpha.look",
        0.3,
        ItemResult::Fail,
        &format!("evidence/{PROVED}/{a}/alpha.look"),
    );
    let r = proof_receipt(
        &w,
        "20260101-0001-proof-G1-S1",
        &a,
        ReceiptLabel::Failed,
        vec![shot, look],
    );
    recorded(&w, 1, &r);
    kept(&run_path(&w, &r, "alpha.shot"), &r, &[("frame.txt", b"new frame\n")]);

    let (data, text) = run(&w, "proof.show", json!({"id": PROVED}));
    let receipt = &data["receipts"][0];
    assert_eq!(receipt["items"][0]["report"], true, "{receipt:#}");
    assert!(receipt["items"][0].get("from").is_none(), "a producer: {receipt:#}");
    assert!(receipt["items"][1].get("report").is_none(), "{receipt:#}");
    assert_eq!(receipt["items"][1]["from"], "alpha.shot", "{receipt:#}");
    assert_eq!(
        receipt["goldens"],
        json!([
            {"item": "alpha.shot", "question": "", "path": "specialists/alpha/proof/golden/alpha.shot/frame.txt",
             "baseline": true},
            {"item": "alpha.shot", "question": "", "path": "specialists/alpha/proof/golden/alpha.shot/sub/side.txt",
             "baseline": true},
        ])
    );
    assert!(text.contains("(report mode: a candidate golden)"), "{text}");
    assert!(
        text.contains("  baseline  alpha.shot specialists/alpha/proof/golden/alpha.shot/frame.txt\n"),
        "{text}"
    );

    // From git at the receipt's integration head, never the work tree's copy.
    w.repo.write(
        "specialists/alpha/proof/golden/alpha.shot/frame.txt",
        "changed in the work tree\n",
    );
    let golden = "specialists/alpha/proof/golden/alpha.shot/frame.txt";
    let (data, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "golden", "file": golden}),
    );
    assert_eq!(text, "old frame\n");
    assert_eq!(data["item"], "alpha.shot");
    let (_, text) = run(
        &w,
        "evidence.file",
        json!({"id": PROVED, "sha": &a[..8], "run": "golden", "file": "specialists/alpha/proof/golden/alpha.shot/sub/side.txt"}),
    );
    assert_eq!(text, "old side\n");
    // Another item's golden directory, and the directory itself, are no golden of the receipt.
    for file in [
        "specialists/alpha/proof/golden/alpha.look/map.txt",
        "specialists/alpha/proof/golden/alpha.shot",
        "specialists/alpha/proof/golden/alpha.shot/",
    ] {
        let err = evidence_refusal(&w, &a, "golden", file);
        assert_eq!(err.code, ErrorCode::NotFound, "{file:?}: {err}");
    }

    // A receipt whose runs ran in no report mode lists no baseline golden.
    let b = subject(2);
    let plain = proof_receipt(
        &w,
        "20260101-0002-proof-G1-S1",
        &b,
        ReceiptLabel::Passed,
        vec![proof_run(
            "alpha.shot",
            0.0,
            ItemResult::Pass,
            &format!("evidence/{PROVED}/{b}/alpha.shot"),
        )],
    );
    recorded(&w, 2, &plain);
    let (data, _) = run(&w, "proof.show", json!({"id": PROVED}));
    assert_eq!(data["receipts"][0]["step"], "20260101-0002-proof-G1-S1");
    assert!(data["receipts"][0].get("goldens").is_none(), "{data:#}");
    let err = evidence_refusal(&w, &b, "golden", golden);
    assert_eq!(err.code, ErrorCode::NotFound, "{err}");
}

/// Specialists §6.5 (batch-10, SP19.e with SP19.f): what the re-measure card reads. `owner state` lists the
/// environment's re-measure that waits for the owner's accept: the head it ran on in full, its step and subject, the
/// specialists whose record holds another fingerprint and how it changed, and each golden directory it captures again
/// with its run (one whose run failed or whose capture lacks a golden file is kept, and says why; a directory naming no
/// item is no capture). `proof show remeasure` lists its receipt with the current files of each directory it captures
/// (`baseline`), and `evidence file remeasure` reads them and the runs' evidence. An accept of its head, or a newer
/// receipt under another fingerprint, leaves no row.
#[test]
fn owner_state_lists_the_remeasure_that_waits() {
    use caster_contracts::ledger::{Provenance, TtyProvenance};
    use caster_contracts::proof::Fingerprint;
    let team = "[specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
                [specialists.alpha]\nname = \"Ana\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/**\"]\n";
    let repo = caster_testkit::FixtureRepo::new("main").config(&config(team).replacen("schema = 1", "schema = 2", 1));
    repo.write(
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.shot\"]\nkind = \"producer\"\ntier = \"baseline\"\ninstrument = \"tools/proof/shot.sh\"\n\
         args = \"{out}\"\n\n[items.\"alpha.look\"]\nkind = \"judge\"\ntier = \"baseline\"\n\
         instrument = \"tools/proof/look.sh\"\nargs = \"{from} {out}\"\nfrom = \"alpha.shot\"\n\n\
         [items.\"alpha.look\".threshold.flip]\nvalue = 0.1\ndirection = \"lower_is_tighter\"\n",
    );
    repo.write("specialists/alpha/proof/golden/alpha.shot/frame.txt", "old frame\n");
    repo.write("specialists/alpha/proof/golden/alpha.look/map.txt", "old map\n");
    repo.write("specialists/alpha/proof/golden/nobody/x.txt", "no item's\n");
    repo.write(
        "specialists/alpha/proof/env.toml",
        &format!(
            "measured = \"{}\"\nstep = \"20260101-0009-proof-remeasure\"\ngolden = [\"golden/alpha.shot\"]\n\n\
             [fingerprint]\nos = \"testos 0\"\n",
            "a".repeat(40)
        ),
    );
    repo.git(&["add", "--", "specialists"]);
    repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam, goldens and record\n\nCaster-Stage: owner",
    ]);
    let w = World::new(repo);
    let head = w.repo.head();
    let (data, _) = run(&w, "owner.state", json!({}));
    assert!(data.get("remeasure").is_none(), "{data:#}");

    // The engine's re-measure on the head under a new fingerprint: alpha.shot passed, alpha.look did not.
    let mut fingerprint = Fingerprint::default();
    fingerprint.os = "testos 1".into();
    let evidence = |item: &str| format!("evidence/remeasure/{head}/{item}");
    let mut shot = proof_run("alpha.shot", 0.0, ItemResult::Pass, &evidence("alpha.shot"));
    shot.value = None;
    let look = proof_run("alpha.look", 0.3, ItemResult::Fail, &evidence("alpha.look"));
    let mut r = Receipt::default();
    r.id = "remeasure".into();
    r.step = "20260101-0002-proof-remeasure".into();
    r.lane_head = head.clone();
    r.integration = head.clone();
    r.subject = head.clone();
    r.label = ReceiptLabel::Failed;
    r.items = vec![shot, look];
    r.fingerprint = fingerprint.clone();
    recorded(&w, 1, &r);
    kept(
        &w.ops.join(evidence("alpha.shot")),
        &r,
        &[("frame.txt", b"new frame\n")],
    );

    let (data, _) = run(&w, "owner.state", json!({}));
    assert_eq!(
        data["remeasure"],
        json!([{
            "sha": head, "step": "20260101-0002-proof-remeasure", "subject": head, "specialists": ["alpha"],
            "changes": ["alpha: OS testos 0 -> testos 1"],
            "goldens": [
                {"dir": "specialists/alpha/proof/golden/alpha.look", "item": "alpha.look",
                 "kept": "its run ended fail: the directory is kept as it is"},
                {"dir": "specialists/alpha/proof/golden/alpha.shot", "item": "alpha.shot"},
            ],
            "at": data["remeasure"][0]["at"],
        }]),
        "{data:#}"
    );

    // Its receipt, with the current files of the directory it captures, and both sides read by `evidence file`.
    let (data, _) = run(&w, "proof.show", json!({"id": "remeasure"}));
    let receipt = &data["receipts"][0];
    assert_eq!(receipt["step"], "20260101-0002-proof-remeasure", "{data:#}");
    assert_eq!(receipt["items"][0]["run"], "alpha.shot", "{receipt:#}");
    let golden = "specialists/alpha/proof/golden/alpha.shot/frame.txt";
    assert_eq!(
        receipt["goldens"],
        json!([{"item": "alpha.shot", "question": "", "path": golden, "baseline": true}]),
        "{receipt:#}"
    );
    let (_, text) = run(
        &w,
        "evidence.file",
        json!({"id": "remeasure", "sha": &head[..8], "run": "golden", "file": golden}),
    );
    assert_eq!(text, "old frame\n");
    let (_, text) = run(
        &w,
        "evidence.file",
        json!({"id": "remeasure", "sha": &head[..8], "run": "alpha.shot", "file": "frame.txt"}),
    );
    assert_eq!(text, "new frame\n");
    let e = registry()
        .run_json(
            &w.ctx(),
            "evidence.file",
            json!({"id": "remeasure", "sha": &head[..8], "run": "golden",
                   "file": "specialists/alpha/proof/golden/alpha.look/map.txt"}),
        )
        .expect_err("a kept directory is no capture");
    assert_eq!(e.code, ErrorCode::NotFound, "{e}");

    // A capture that lacks a file the golden holds keeps the directory, as the engine's accept does.
    let shot_dir = w.ops.join(evidence("alpha.shot"));
    kept(
        &shot_dir,
        &r,
        &[(
            "other.txt",
            b"other
",
        )],
    );
    let (data, _) = run(&w, "owner.state", json!({}));
    assert_eq!(
        data["remeasure"][0]["goldens"][1]["kept"],
        "the capture gives no frame.txt, which the golden holds: the directory is kept as it is",
        "{data:#}"
    );
    kept(
        &shot_dir,
        &r,
        &[(
            "frame.txt",
            b"new frame
",
        )],
    );

    // A newer receipt under another fingerprint: the engine waits on no older re-measure.
    let mut other = Receipt::default();
    other.id = "G1-S1".into();
    other.step = "20260101-0003-proof-G1-S1".into();
    other.lane_head = subject(4);
    other.integration = head.clone();
    other.subject = subject(3);
    other.label = ReceiptLabel::Passed;
    other.fingerprint.os = "testos 2".into();
    recorded(&w, 2, &other);
    let (data, _) = run(&w, "owner.state", json!({}));
    assert!(data.get("remeasure").is_none(), "{data:#}");
    // Under the same fingerprint it waits again, until the owner's accept of its head.
    other.step = "20260101-0004-proof-G1-S1".into();
    other.fingerprint = fingerprint;
    recorded(&w, 3, &other);
    let (data, _) = run(&w, "owner.state", json!({}));
    assert_eq!(data["remeasure"][0]["sha"], head, "{data:#}");
    let mut act = OwnerAct::default();
    act.act = ActKind::Accept;
    act.sha = Some(head.clone());
    act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
    w.event(4, Event::OwnerAct(act));
    let (data, _) = run(&w, "owner.state", json!({}));
    assert!(data.get("remeasure").is_none(), "{data:#}");
}
