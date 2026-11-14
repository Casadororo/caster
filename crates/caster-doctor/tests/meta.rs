//! The doctor op as a whole, report, version and schema.

mod common;

use caster_contracts::adopt::{CheckResult, CheckStatus};
use caster_contracts::input::{
    DoctorInput, ReportInput, SchemaDumpInput, SchemaListInput, SchemaShowInput, VersionInput,
};
use caster_contracts::ledger::{ActKind, Event, OwnerAct, Provenance, Role, Source, TtyProvenance};
use caster_contracts::{ENVELOPE, ErrorCode};
use caster_doctor::{DoctorOp, ReportOp, SchemaDumpOp, SchemaListOp, SchemaShowOp, VersionOp};
use caster_io::ledger::Ledger;
use caster_op::{Ctx, DoctorCheck, Op, RenderOpts, RenderText};
use common::*;
use std::sync::Arc;

/// A canary credential: it matches the API key pattern, so it is never written anywhere caster writes.
/// Assembled by `concat!` so the repository never holds a key-shaped literal (AGENTS.md).
const CANARY: &str = concat!("sk-", "ant-", "api03-", "CANARYcanary0123456789abcdefCANARY");
/// The part of the canary that must not survive any redaction.
const CANARY_CORE: &str = "CANARYcanary0123456789";

fn doctor(ctx: &Ctx, input: DoctorInput) -> caster_doctor::Out<caster_contracts::adopt::DoctorReport> {
    DoctorOp::run(ctx, input).unwrap()
}

fn text<T: RenderText>(out: &T) -> String {
    let mut s = String::new();
    out.render_text(&mut s, &RenderOpts::default());
    s
}

/// A check that panics.
struct Panics;

impl DoctorCheck for Panics {
    fn id(&self) -> &'static str {
        "ZZZ001"
    }

    fn family(&self) -> &'static str {
        "ZZZ"
    }

    fn run(&self, _ctx: &Ctx) -> CheckResult {
        panic!("a check that panics")
    }
}

#[test]
fn doctor_op_runs_every_check_and_reports_findings() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    let mut input = DoctorInput::default();
    input.fix_plan = true;
    let out = doctor(&ctx, input);
    assert_eq!(out.checks.len(), caster_doctor::CHECK_IDS.len());
    // No hooks are installed: GIT001 fails, so the report has findings (exit 10).
    assert!(!out.ok);
    assert!(
        out.checks
            .iter()
            .any(|c| c.id == "GIT001" && c.status == CheckStatus::Fail)
    );
    assert_eq!(
        out.fix_plan.first().map(String::as_str),
        Some("git config core.hooksPath .caster/hooks")
    );
    let t = text(&out);
    assert!(t.contains("FAIL GIT001"), "{t}");
    assert!(
        t.contains("Fix plan:\n  1. git config core.hooksPath .caster/hooks"),
        "{t}"
    );
    assert!(t.contains("doctor: findings: "), "{t}");
}

#[test]
fn doctor_op_is_ok_when_nothing_fails() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    let exe = w.machine.exe.clone().unwrap();
    fake_exe(&exe);
    let path = exe.parent().unwrap().display().to_string();
    let mut ctx = w.ctx_with(&[("PATH", &path)]);
    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    let out = doctor(&ctx, DoctorInput::default());
    let failing: Vec<&CheckResult> = out.checks.iter().filter(|c| c.status == CheckStatus::Fail).collect();
    assert!(failing.is_empty(), "{failing:#?}");
    assert!(out.ok);
    assert!(text(&out).contains("doctor: ok: "));
}

#[test]
fn doctor_op_selects_checks_by_id_or_family() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    let mut input = DoctorInput::default();
    input.checks = vec!["git".into(), "BIN001,WIN001".into()];
    let out = doctor(&ctx, input);
    let ids: Vec<&str> = out.checks.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "GIT001", "GIT002", "GIT003", "GIT004", "GIT005", "GIT006", "WIN001", "BIN001"
        ]
    );
    let mut input = DoctorInput::default();
    input.checks = vec!["GIT999".into()];
    let e = DoctorOp::run(&ctx, input).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
}

#[test]
fn doctor_op_shows_a_short_selection_in_full() {
    let w = World::new(&quiet_config());
    let mut act = OwnerAct::default();
    act.act = ActKind::Hold;
    let mut tty = TtyProvenance::default();
    tty.user = "owner".into();
    act.provenance = Some(Provenance::Tty(tty));
    Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            caster_op::fakes::epoch(),
            Event::OwnerAct(act),
            Source::cli("hold", Role::Owner),
        )
        .unwrap();
    let ctx = w.ctx();
    let mut input = DoctorInput::default();
    input.checks = vec!["RUL002".into()];
    let t = text(&doctor(&ctx, input));
    assert!(t.starts_with("pass RUL002  1 owner act(s)"), "{t}");
    assert!(t.contains("hold at a terminal"), "{t}");
    assert!(
        t.ends_with("doctor: ok: 1 passed, 0 warnings, 0 failures, 0 skipped\n"),
        "{t}"
    );
}

#[test]
fn doctor_op_survives_a_panicking_check() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.checks = Arc::new(vec![Box::new(Panics) as Box<dyn DoctorCheck>]);
    let out = doctor(&ctx, DoctorInput::default());
    assert_eq!(out.checks.len(), 1);
    assert_eq!(out.checks[0].id, "ZZZ001");
    assert_eq!(out.checks[0].status, CheckStatus::Fail);
    assert!(!out.ok);
}

#[test]
fn doctor_op_rules_show_strength_and_liveness() {
    let w = World::new(&config(
        "[git]\nrequire_private = false\n\n[[policy.deny_bash]]\npattern = '^make deploy'\nreason = \"no deploys\"\n",
    ));
    w.install_hooks(VERIFY);
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(None);
    let mut input = DoctorInput::default();
    input.rules = true;
    let out = doctor(&ctx, input);
    assert!(out.checks.is_empty(), "--rules alone shows the rules only");
    assert!(out.ok);
    let rule = |id: &str| out.rules.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id}"));
    // cli-only rule: live. Hook rules: not live without the plugin. Git hooks are installed.
    assert!(rule("R-SCOPE-01").live);
    assert!(!rule("R-GIT-04").live);
    assert!(!rule("R-GATE-01").live, "R-GATE-01 also needs hook:post-commit");
    assert!(rule("R-PROJ-1").enforced_by.iter().any(|e| e == "hook:pre-tool-use"));
    assert!(!out.rules.iter().any(|r| r.id.ends_with('*')));
    let t = text(&out);
    assert!(t.contains("R-SCOPE-01  hard       live"), "{t}");
    assert!(t.contains("R-GIT-04    soft       not live"), "{t}");

    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    let mut input = DoctorInput::default();
    input.rules = true;
    let out = doctor(&ctx, input);
    assert!(
        out.rules.iter().all(|r| r.live),
        "{:?}",
        out.rules.iter().filter(|r| !r.live).collect::<Vec<_>>()
    );
}

#[test]
fn report_has_no_canary() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx_with(&[
        ("ANTHROPIC_API_KEY", CANARY),
        ("HOME", &w.repo.scratch().display().to_string()),
    ]);

    // A Claude home with a credential and a transcript holding the canary: never read.
    let claude = w.repo.scratch().join("claude-home");
    std::fs::create_dir_all(claude.join("projects").join("p")).unwrap();
    std::fs::write(
        claude.join(".credentials.json"),
        format!("{{\"accessToken\":\"{CANARY}\"}}"),
    )
    .unwrap();
    std::fs::write(
        claude.join("projects").join("p").join("t.jsonl"),
        format!("{{\"message\":{{\"content\":\"{CANARY}\"}}}}\n"),
    )
    .unwrap();
    ctx.claude_home = Some(claude);

    // A misplaced secret in the user config, prompt text in the ledger and a header in hooks.log.
    ctx.user.claude.cli = CANARY.to_string();
    let mut act = OwnerAct::default();
    act.act = ActKind::Answer;
    act.question = Some(1);
    act.answer = Some(format!("use {CANARY} for now"));
    let mut tty = TtyProvenance::default();
    tty.user = "owner".into();
    act.provenance = Some(Provenance::Tty(tty));
    Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            caster_op::fakes::epoch(),
            Event::OwnerAct(act),
            Source::cli("ask.answer", Role::Owner),
        )
        .unwrap();
    std::fs::write(
        w.ops.join("hooks.log"),
        format!("2026-01-01T00:00:00Z pre-tool-use: request failed, header x-api-key: {CANARY}\n"),
    )
    .unwrap();

    let out_file = w.repo.scratch().join("bundle").join("report.md");
    let mut input = ReportInput::default();
    input.out = Some(out_file.clone());
    let out = ReportOp::run(&ctx, input).unwrap();
    let bundle = std::fs::read_to_string(&out_file).unwrap();
    let json = serde_json::to_string(&out.0).unwrap();
    for surface in [&bundle, &json, &text(&out)] {
        assert!(!surface.contains(CANARY_CORE), "the canary leaked:\n{surface}");
    }
    assert!(out.redactions >= 2, "{}", out.redactions);
    assert_eq!(out.included, ["versions", "config", "doctor", "ledger", "hooks.log"]);
    assert!(bundle.contains("\"answer\":\"[omitted]\""), "{bundle}");
    assert!(bundle.contains("[redacted: "), "{bundle}");
    assert!(
        !bundle.contains(&w.repo.scratch().display().to_string()),
        "home paths become ~"
    );
}

#[test]
fn doctor_report_defaults_to_the_ops_dir() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    let out = ReportOp::run(&ctx, ReportInput::default()).unwrap();
    let path = std::path::PathBuf::from(&out.path);
    assert!(path.starts_with(w.ops.join("reports")), "{}", out.path);
    assert!(path.is_file());
    let mut input = ReportInput::default();
    input.out = Some(w.repo.scratch().to_path_buf());
    assert_eq!(ReportOp::run(&ctx, input).unwrap_err().code, ErrorCode::Usage);
}

#[test]
fn doctor_version_names_the_contract_and_target() {
    let ctx = caster_op::fakes::ctx(std::path::Path::new("."));
    let v = VersionOp::run(&ctx, VersionInput::default()).unwrap();
    assert_eq!(v.version, version());
    assert_eq!(v.contract, ENVELOPE);
    assert!(!v.target.is_empty());
    assert!(text(&v).starts_with(&format!("caster {} (caster/1, ", version())));
}

#[test]
fn doctor_schema_list_show_and_dump() {
    let ctx = caster_op::fakes::ctx(std::path::Path::new("."));
    let list = SchemaListOp::run(&ctx, SchemaListInput::default()).unwrap();
    assert_eq!(list.contracts.len(), caster_contracts::schemas().len());
    assert!(list.contracts.iter().any(|c| c == "caster.doctor/1"));

    let mut i = SchemaShowInput::default();
    i.name = "caster.status.card".into();
    let show = SchemaShowOp::run(&ctx, i).unwrap();
    assert_eq!(show.name, "caster.status.card/1");
    assert!(show.schema.get("properties").is_some() || show.schema.get("$defs").is_some());
    let mut i = SchemaShowInput::default();
    i.name = "caster.nope/1".into();
    assert_eq!(SchemaShowOp::run(&ctx, i).unwrap_err().code, ErrorCode::NotFound);

    // The dump reproduces the repository's committed schemas byte for byte.
    let dir = tempfile::tempdir().unwrap();
    let mut i = SchemaDumpInput::default();
    i.dir = dir.path().to_path_buf();
    let dump = SchemaDumpOp::run(&ctx, i).unwrap();
    assert_eq!(dump.written.len(), list.contracts.len());
    let repo_schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    for rel in &dump.written {
        let ours = std::fs::read_to_string(dir.path().join(rel)).unwrap();
        let committed = std::fs::read_to_string(repo_schemas.join(rel)).unwrap_or_default();
        assert_eq!(ours, committed, "{rel} differs from schemas/{rel}");
    }
}
