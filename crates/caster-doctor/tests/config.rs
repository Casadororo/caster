//! The config ops: validate and explain goldens, get with its sources, show, paths and migrate.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::config::FindingLevel;
use caster_contracts::input::{
    ConfigExplainInput, ConfigGetInput, ConfigMigrateInput, ConfigPathsInput, ConfigShowInput, ConfigValidateInput,
};
use caster_doctor::{ConfigExplainOp, ConfigGetOp, ConfigMigrateOp, ConfigPathsOp, ConfigShowOp, ConfigValidateOp};
use caster_op::{Op, RenderOpts, RenderText};
use common::*;
use serde_json::json;

fn text<T>(out: &T) -> String
where
    T: RenderText,
{
    let mut s = String::new();
    out.render_text(&mut s, &RenderOpts::default());
    s
}

fn explain(key: &str) -> caster_doctor::Out<caster_contracts::config::KeyDoc> {
    let mut i = ConfigExplainInput::default();
    i.key = key.into();
    ConfigExplainOp::run(&caster_op::fakes::ctx(std::path::Path::new(".")), i).unwrap()
}

fn get(
    ctx: &caster_op::Ctx,
    key: &str,
) -> Result<caster_doctor::Out<caster_contracts::meta::ConfigGet>, caster_contracts::CasterError> {
    let mut i = ConfigGetInput::default();
    i.key = key.into();
    ConfigGetOp::run(ctx, i)
}

#[test]
fn doctor_config_validate_golden() {
    let w = World::new(&config(
        "[git]\nrequire_private = false\n\n[ids]\ntrack = \"(a|b\"\n\n[claude]\ncli = \"claude\"\n\n[lane]\nstal_min = 5\n",
    ));
    let ctx = w.ctx();
    std::fs::write(
        ctx.user_file.as_ref().unwrap(),
        "schema = 1\n\n[quota]\nrefresh_sec = 60\n",
    )
    .unwrap();
    let out = ConfigValidateOp::run(&ctx, ConfigValidateInput::default()).unwrap();
    assert!(!out.ok);
    assert!(
        out.findings
            .iter()
            .any(|f| f.id == "CFG002" && f.level == FindingLevel::Error)
    );
    insta::assert_snapshot!("config_validate_text", text(&out));
    insta::assert_json_snapshot!("config_validate_json", &out.0);
}

#[test]
fn doctor_config_validate_clean_config_is_ok() {
    let w = World::new(&quiet_config());
    let out = ConfigValidateOp::run(&w.ctx(), ConfigValidateInput::default()).unwrap();
    assert!(out.ok, "{:?}", out.findings);
    assert!(out.findings.is_empty(), "{:?}", out.findings);
    assert_eq!(text(&out), "config: ok\n");
}

#[test]
fn doctor_config_validate_outside_a_project_validates_the_user_config() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = caster_op::fakes::ctx(dir.path());
    let user = dir.path().join("user.toml");
    std::fs::write(&user, "schema = 1\n\n[gate]\nverify = \"x\"\n").unwrap();
    ctx.user_file = Some(user);
    let out = ConfigValidateOp::run(&ctx, ConfigValidateInput::default()).unwrap();
    assert!(!out.ok);
    assert!(
        out.findings
            .iter()
            .any(|f| f.level == FindingLevel::Info && f.message.contains("only the user config"))
    );
    assert!(out.findings.iter().any(|f| f.id == "CFG002"));
}

#[test]
fn doctor_config_explain_golden() {
    let mut all = String::new();
    for key in ["gate.verify", "ids.track", "projects.acme.repo", "roles.lane.model"] {
        all.push_str(&text(&explain(key)));
        all.push('\n');
    }
    insta::assert_snapshot!("config_explain_text", all);
    insta::assert_json_snapshot!("config_explain_json", &explain("git.require_private").0);
}

#[test]
fn doctor_config_explain_unknown_key_is_usage_with_a_hint() {
    let mut i = ConfigExplainInput::default();
    i.key = "gate.verfy".into();
    let e = ConfigExplainOp::run(&caster_op::fakes::ctx(std::path::Path::new(".")), i).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("gate.verify"), "{}", e.message);
}

#[test]
fn doctor_config_get_names_the_source() {
    let w = World::new(&config("[git]\nrequire_private = false\n\n[lane]\nstall_min = 7\n"));
    let ctx = w.ctx();
    std::fs::write(
        ctx.user_file.as_ref().unwrap(),
        "schema = 1\n\n[quota]\nrefresh_secs = 60\n",
    )
    .unwrap();
    let mut ctx = ctx;
    let (user, file) = caster_core::config::load_user(ctx.user_file.as_deref()).unwrap();
    ctx.user = user;
    ctx.user_file = file;

    let g = get(&ctx, "gate.verify").unwrap();
    assert_eq!((g.value.clone(), g.source.as_str()), (json!(VERIFY), "project"));
    let g = get(&ctx, "lane.stall_min").unwrap();
    assert_eq!((g.value.clone(), g.source.as_str()), (json!(7), "project"));
    let g = get(&ctx, "gate.timeout_min").unwrap();
    assert_eq!((g.value.clone(), g.source.as_str()), (json!(30), "default"));
    let g = get(&ctx, "quota.refresh_secs").unwrap();
    assert_eq!((g.value.clone(), g.source.as_str()), (json!(60), "user"));
    let g = get(&ctx, "claude.home").unwrap();
    assert_eq!((g.value.clone(), g.source.as_str()), (json!(""), "default"));
    let mut quiet = RenderOpts::default();
    quiet.quiet = true;
    let mut s = String::new();
    get(&ctx, "gate.verify").unwrap().render_text(&mut s, &quiet);
    assert_eq!(s, format!("{VERIFY}\n"));
    assert_eq!(get(&ctx, "gate.nope").unwrap_err().code, ErrorCode::Usage);
}

#[test]
fn doctor_config_show_and_paths() {
    let w = World::new(&config("[git]\nrequire_private = false\n"));
    let ctx = w.ctx();
    let mut i = ConfigShowInput::default();
    i.effective = true;
    let eff = ConfigShowOp::run(&ctx, i).unwrap();
    assert!(eff.effective);
    let p = eff.project.as_ref().unwrap();
    assert_eq!(p.project.id, "fixture");
    assert!(text(&eff).contains("[gate]"), "{}", text(&eff));
    let raw = ConfigShowOp::run(&ctx, ConfigShowInput::default()).unwrap();
    assert!(!raw.effective);
    assert_eq!(raw.project.as_ref().unwrap().project.id, "fixture");

    let paths = ConfigPathsOp::run(&ctx, ConfigPathsInput::default()).unwrap();
    assert!(paths.project_file.as_deref().unwrap().ends_with("caster.toml"));
    assert!(
        paths
            .hooks_dir
            .as_deref()
            .unwrap()
            .replace('\\', "/")
            .ends_with(".caster/hooks")
    );
    assert_eq!(paths.ops_dir.as_deref(), Some(w.ops.display().to_string().as_str()));
    assert!(text(&paths).starts_with("root "), "{}", text(&paths));
}

#[test]
fn doctor_config_show_propagates_an_invalid_config() {
    let w = World::new(&config("[claude]\ncli = \"claude\"\n"));
    let e = ConfigShowOp::run(&w.ctx(), ConfigShowInput::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigScope);
}

#[test]
fn doctor_config_migrate_plans_then_applies() {
    let w = World::new(&quiet_config());
    // Current already: nothing to do.
    let out = ConfigMigrateOp::run(&w.ctx(), ConfigMigrateInput::default()).unwrap();
    assert!(out.plan.steps.is_empty());
    assert!(text(&out).contains("nothing to migrate"));

    // A file from before the schema key.
    let file = w.root().join("caster.toml");
    let old = quiet_config().replacen("schema = 1\n\n", "", 1);
    std::fs::write(&file, &old).unwrap();
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let out = ConfigMigrateOp::run(&ctx, ConfigMigrateInput::default()).unwrap();
    assert_eq!((out.from_schema, out.to_schema), (0, 1));
    assert_eq!(out.plan.steps.len(), 1);
    assert!(out.result.is_none());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), old, "--plan writes nothing");

    ctx.opts.plan = false;
    let out = ConfigMigrateOp::run(&ctx, ConfigMigrateInput::default()).unwrap();
    assert!(out.result.is_some());
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(now.starts_with("schema = 1\n"), "{now}");
    assert!(caster_core::config::Project::load(&file).is_ok());

    // A schema-1 file that sets a specialist does not load until migrate raises it to schema 2.
    let with_specialist = format!(
        "{}\n[specialists.head]\nslices = [\"H*\"]\ncharter = \"H0\"\nowns = [\"src/head/**\"]\n",
        quiet_config()
    );
    std::fs::write(&file, &with_specialist).unwrap();
    let e = caster_core::config::Project::load(&file).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
    let out = ConfigMigrateOp::run(&w.ctx(), ConfigMigrateInput::default()).unwrap();
    assert_eq!((out.from_schema, out.to_schema), (1, 2));
    let now = std::fs::read_to_string(&file).unwrap();
    assert_eq!(now, with_specialist.replacen("schema = 1", "schema = 2", 1));
    assert!(caster_core::config::Project::load(&file).is_ok());
    let out = ConfigMigrateOp::run(&w.ctx(), ConfigMigrateInput::default()).unwrap();
    assert!(text(&out).contains("caster.toml is at schema 2: nothing to migrate"));

    // A newer schema cannot be migrated down.
    std::fs::write(&file, quiet_config().replace("schema = 1", "schema = 3")).unwrap();
    let e = ConfigMigrateOp::run(&w.ctx(), ConfigMigrateInput::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigSchemaNewer);
}
