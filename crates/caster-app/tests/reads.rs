//! The read impls of D1a's commands over the golden demo world (docs/design/app.md §6.1): each command's JSON
//! is snapshotted with insta (the frontend's test IPC answers from these snapshots, §6.3), the reads equal the
//! CLI's data, inputs are checked before anything else, and every file the app writes lies under its data dir.

mod common;

use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::ipc::types::Theme;
use caster_app::paths::{AppPaths, DATA_ENV, DataSource};
use caster_app::projects::LaunchOpts;
use caster_app::reads;
use caster_contracts::ErrorCode;
use caster_contracts::state::StatusSnapshot;
use caster_op::{Effect, GlobalOpts};
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

fn snap(name: &str, v: &Value, scratch: &Path) {
    insta::assert_json_snapshot!(name, redact(v, scratch));
}

#[test]
fn app_commands_answer_on_the_demo_world() {
    let app = App::new();
    let core = &app.core;
    let scratch = app.world.scratch();

    snap("app_info", &json(&reads::app_info(core)), scratch);
    // Before any round the card is absent; `project_status` computes one now.
    snap(
        "projects_list_before_a_round",
        &json(&reads::projects_list(core)),
        scratch,
    );
    let status = reads::project_status(core, "demo").expect("a status for the demo project");
    assert_eq!(status.card.project, "demo");
    snap("project_status", &json(&status), scratch);
    snap("projects_list", &json(&reads::projects_list(core)), scratch);
    snap("app_mode", &json(&caster_app::launcher::app_mode(core)), scratch);
    reads::project_refresh(core, Some("demo")).expect("a known project");
    reads::project_refresh(core, None).expect("every project");
    snap("settings_get", &json(&reads::settings_get(core)), scratch);
    let set = reads::settings_set(core, &json!({"theme": "dark"})).unwrap();
    assert_eq!(set.theme, Theme::Dark);
    snap("settings_set", &json(&set), scratch);
    assert_eq!(reads::settings_get(core).theme, Theme::Dark, "the change is kept");
}

#[test]
fn settings_devtools_enable_requires_native_confirm() {
    let app = App::new();
    let core = &app.core;
    let confirm = std::sync::Arc::new(FakeConfirm::new(Choice::Cancel));
    core.set_confirm(confirm.clone());

    let unchanged = reads::settings_set(core, &json!({"devtools": true, "theme": "dark"})).unwrap();
    assert!(!unchanged.devtools && unchanged.theme == Theme::System);
    assert!(!core.paths.settings().exists(), "cancelling writes nothing");
    assert_eq!(confirm.shown().len(), 1);

    let confirm = std::sync::Arc::new(FakeConfirm::new(Choice::Act));
    core.set_confirm(confirm.clone());
    let enabled = reads::settings_set(core, &json!({"devtools": true})).unwrap();
    assert!(enabled.devtools);
    assert_eq!(confirm.shown().len(), 1);
    let disabling = reads::settings_set(core, &json!({"devtools": false})).unwrap();
    assert!(!disabling.devtools);
    assert_eq!(confirm.shown().len(), 1, "turning DevTools off needs no confirm");
}

#[test]
fn app_reads_match_cli_data() {
    let app = App::new();
    let core = &app.core;
    // The CLI's context on the same world: `caster -C <repo>` with the world's environment.
    let mut opts = GlobalOpts::default();
    opts.json = true;
    opts.project = Some(app.world.root().to_path_buf());
    let ctx = caster::app_context(&opts, app.world.env_facts()).expect("a CLI context");
    let registry = caster::registry();

    // `project_status` is `caster status --full`'s `caster.status/1` data; both call
    // `caster_state::snapshot(ctx, Full)`, `card.at` aside.
    let app_status = json(&reads::project_status(core, "demo").unwrap());
    let cli_status = registry.run_json(&ctx, "status", json!({"full": true})).unwrap().json;
    let without_time = |mut v: Value| {
        v["card"]["at"] = Value::Null;
        v
    };
    assert_eq!(without_time(app_status), without_time(cli_status));

    // Each card of `projects_list` is `caster status`'s card (`caster.status.card/1`).
    let view = json(&reads::projects_list(core));
    let mut app_card = view["projects"][0]["card"].clone();
    let mut cli_card = registry.run_json(&ctx, "status", json!({})).unwrap().json;
    app_card["at"] = Value::Null;
    cli_card["at"] = Value::Null;
    assert_eq!(app_card, cli_card);

    // The quota tick's registry read is the CLI's `quota` data.
    let app_quota = reads::run_read(core, &ctx, "quota", json!({})).unwrap();
    let cli_quota = registry.run_json(&ctx, "quota", json!({})).unwrap().json;
    assert_eq!(app_quota, cli_quota);
}

#[test]
fn app_registry_reads_are_read_only() {
    let app = App::new();
    let registry = caster::registry();
    for op in reads::READ_OPS {
        let e = registry.get(op).unwrap_or_else(|| panic!("{op} is registered"));
        assert!(matches!(e.effect, Effect::Read), "{op} is {:?}", e.effect);
    }
    let factory = app.core.slot("demo").and_then(|s| s.factory().cloned()).unwrap();
    let ctx = factory().unwrap();
    for op in ["hold", "queue.note", "status", "no.such.op"] {
        let e = reads::run_read(&app.core, &ctx, op, json!({})).unwrap_err();
        assert_eq!(e.code, ErrorCode::Internal, "{op}");
    }
}

#[test]
fn app_inputs_are_checked_before_anything_else() {
    let app = App::new();
    let core = &app.core;
    for bad in ["", "../demo", "C:/Windows", "demo2", "x".repeat(500).as_str()] {
        assert_eq!(
            reads::project_status(core, bad).unwrap_err().code,
            ErrorCode::Usage,
            "{bad:?}"
        );
        assert_eq!(
            caster_app::launcher::launcher_open(core, bad).unwrap_err().code,
            ErrorCode::Usage,
            "a row key, never a path: {bad:?}"
        );
        assert_eq!(
            reads::project_refresh(core, Some(bad)).unwrap_err().code,
            ErrorCode::Usage
        );
    }
    let long = reads::project_status(core, &"x".repeat(500)).unwrap_err();
    assert!(long.message.len() < 120, "the echoed ID is clipped: {}", long.message);
    for bad in [
        json!({"drafts": {"unknown": "a draft"}}),
        json!({"theme": "neon"}),
        json!({"file": "C:/x.json"}),
        json!("dark"),
    ] {
        assert_eq!(
            reads::settings_set(core, &bad).unwrap_err().code,
            ErrorCode::Usage,
            "{bad}"
        );
    }
    assert!(!core.paths.settings().exists(), "a refused patch writes nothing");
}

#[test]
fn app_data_dir_override_moves_every_file() {
    let app = App::new();
    let core = &app.core;
    let root = app.data_dir();
    // Every file the app writes for itself goes under the one root.
    for p in core.paths.all() {
        assert!(p.starts_with(&root), "{} is outside {}", p.display(), root.display());
    }
    reads::settings_set(core, &json!({"close_to_tray": true})).unwrap();
    let g = caster_app::geometry::Geometry {
        width: Some(1300.0),
        ..Default::default()
    };
    caster_app::geometry::save(&core.paths, &core.geometry_to_save(g)).unwrap();
    core.log_error(
        "test",
        &caster_contracts::CasterError::new(ErrorCode::Io, "a fixed message"),
    );
    let written: Vec<String> = walk(&root);
    assert_eq!(written, vec!["app.log", "settings.json", "window.json"], "{written:?}");
    // The world's platform data dirs (where `LOCALAPPDATA` points) stay empty: the app never derives its files
    // from the environment's data dirs.
    for d in ["localdata", "appdata"] {
        assert!(walk(&app.world.scratch().join(d)).is_empty(), "{d} gained files");
    }

    // The override's order: `--data-dir`, then `CASTER_APP_DATA`, then the default.
    let cwd = app.world.scratch();
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    vars.insert(DATA_ENV.into(), cwd.join("from-env").to_string_lossy().into_owned());
    let env = caster_op::EnvFacts::from_vars(vars, false, false);
    let p = AppPaths::resolve(Some(&cwd.join("from-flag")), &env, cwd).unwrap();
    assert_eq!((p.root.clone(), p.source), (cwd.join("from-flag"), DataSource::Flag));
    let p = AppPaths::resolve(None, &env, cwd).unwrap();
    assert_eq!((p.root.clone(), p.source), (cwd.join("from-env"), DataSource::Env));
    assert!(
        p.webview2().starts_with(cwd.join("from-env")),
        "the WebView2 profile moves too"
    );
}

/// Every file under `dir`, relative, with forward slashes, sorted.
fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn app_projects_empty_without_config_entries() {
    let world = caster_testkit::worlds::status_demo();
    let launch = LaunchOpts {
        data_dir: Some(world.scratch().join("app-data")),
        ..LaunchOpts::default()
    };
    let core = core_for(&world, launch);
    let view = reads::projects_list(&core);
    assert!(view.projects.is_empty() && view.focused.is_none());
    snap("projects_list_empty", &json(&view), world.scratch());
    let info = reads::app_info(&core);
    assert!(
        info.user_config.as_deref().is_some_and(|f| f.ends_with("config.toml")),
        "the empty state names the user config: {:?}",
        info.user_config
    );
}

#[test]
fn app_dump_holds_every_read() {
    let app = App::new();
    let d = reads::dump(&app.core);
    for key in ["app_info", "projects_list", "project_status", "settings_get"] {
        assert!(d.get(key).is_some(), "{key}");
    }
    let s: StatusSnapshot = serde_json::from_value(d["project_status"]["demo"].clone()).expect("a caster.status/1");
    assert_eq!(s.card.project, "demo");
    let ids: Vec<&str> = s.slices.iter().map(|x| x.id.as_str()).collect();
    for id in ["G1-S1", "G1-S2", "G2-S1"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    assert!(
        d["projects_list"]["projects"][0]["card"].is_object(),
        "the dump rounds every project first"
    );
}

/// Every file under `dir` with its modification time, `.git` dirs aside.
fn stamps(dir: &Path) -> BTreeMap<std::path::PathBuf, std::time::SystemTime> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if e.file_name() != ".git" {
                out.extend(stamps(&p));
            }
        } else if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
            out.insert(p, t);
        }
    }
    out
}

#[test]
fn app_quota_tick_writes_only_the_shared_quota_cache() {
    let world = caster_testkit::worlds::status_demo();
    let text = std::fs::read_to_string(&world.user_file)
        .unwrap()
        .replace("claude = false", "claude = true");
    std::fs::write(&world.user_file, text).unwrap();
    let core = core_for(&world, launch_c(&world));
    assert!(core.quota_period().is_some(), "quotas are on");
    let ctx = core.slot("demo").unwrap().factory().unwrap()().unwrap();
    let providers: Vec<&str> = ctx.providers.quotas.iter().map(|q| q.name()).collect();
    assert_eq!(providers, ["claude"], "the app reads Claude quota only");
    // The quota tick runs the registry op `quota`, which keeps the CLI's own quota cache (architecture §5), shared
    // with the CLI: the one place outside the app data dir where the D1a app may write (§3.11).
    let cache = caster_state::paths::quota_dir(&core.user);
    assert!(!cache.starts_with(&core.paths.root));
    assert!(
        cache.starts_with(world.scratch().join("opsroot")),
        "{}",
        cache.display()
    );

    // The world's Claude home has no credentials, so the read fails before any request leaves the machine.
    let before = stamps(world.scratch());
    let _ = core.read_quota();
    let written: Vec<_> = stamps(world.scratch())
        .into_iter()
        .filter(|(p, t)| before.get(p) != Some(t))
        .map(|(p, _)| p)
        .collect();
    for p in &written {
        assert!(
            p.starts_with(&cache) || p.starts_with(&core.paths.root),
            "the quota tick wrote {}",
            p.display()
        );
    }
}

#[test]
fn project_status_reads_no_executor_quota() {
    let world = caster_testkit::worlds::status_demo();
    // A Kimi executor with its quota on, in the user config: the app must still read Claude's quota alone.
    let scratch = world.scratch().display().to_string().replace('\\', "/");
    let kimi = format!(
        "\n[[executors]]\nname = \"kimi\"\nkind = \"kimi\"\nproject = \"demo\"\nclone = '{scratch}/clone'\n\
         home = '{scratch}/home'\ncli = 'caster-test-no-kimi'\nquota = true\n"
    );
    let text = std::fs::read_to_string(&world.user_file)
        .unwrap()
        .replace("claude = false", "claude = true");
    std::fs::write(&world.user_file, text + &kimi).unwrap();
    let core = core_for(&world, launch_c(&world));
    let ctx = core.slot("demo").unwrap().factory().unwrap()().unwrap();
    let providers: Vec<&str> = ctx.providers.quotas.iter().map(|q| q.name()).collect();
    assert_eq!(
        providers,
        ["claude"],
        "no executor quota is read, whatever the user config lists"
    );
    let quota = reads::run_read(&core, &ctx, "quota", json!({})).unwrap();
    assert!(
        !quota.to_string().to_lowercase().contains("kimi"),
        "the quota read names no executor: {quota}"
    );
}

#[test]
fn app_second_instance_never_acts() {
    let app = App::new();
    let core = &app.core;
    let root = app.world.root();
    let project_before = stamps(root);
    let app_data_before = stamps(&core.paths.root);
    let argv = |a: &[&str]| -> Vec<String> {
        std::iter::once("caster-app")
            .chain(a.iter().copied())
            .map(String::from)
            .collect()
    };
    let target = |a: &[&str], cwd: &Path| caster_app::second_launch_target(core, &argv(a), cwd);
    let plain_root = caster_app::paths::plain(&std::fs::canonicalize(root).unwrap());
    let same =
        |p: Option<std::path::PathBuf>| p.map(|p| caster_app::paths::plain(&std::fs::canonicalize(&p).unwrap_or(p)));
    assert_eq!(
        same(target(&["-C", "."], root)),
        Some(plain_root.clone()),
        "relative to the second launch"
    );
    let name = root.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        same(target(&["-C", name], root.parent().unwrap())),
        Some(plain_root.clone())
    );
    let abs = root.to_string_lossy().into_owned();
    let named = target(&["-C", &abs], app.world.scratch()).unwrap();
    assert!(
        !named.to_string_lossy().starts_with(r"\\?\"),
        "a plain path: {}",
        named.display()
    );
    assert_eq!(same(Some(named)), Some(plain_root.clone()));
    assert_eq!(same(target(&["--project", "demo"], root)), Some(plain_root.clone()));
    assert_eq!(
        target(&["--dir", "."], root),
        None,
        "the initial-launch alias is not accepted"
    );
    assert_eq!(
        target(&["--project", "nope", "--write-ipc", "x"], root),
        None,
        "everything else is ignored"
    );
    // Switching to the project a second launch names opens it; nothing else happens.
    let mode = caster_app::launcher::open_path(core, &plain_root).unwrap();
    assert_eq!(mode.project.as_deref(), Some("demo"));
    assert_eq!(stamps(root), project_before, "no ledger act or project file write");
    // Opening a project puts it first in the launcher's recent list; nothing else in the app data dir changes.
    let mut after = stamps(&core.paths.root);
    after.retain(|p, _| p != &core.paths.launcher());
    assert_eq!(after, app_data_before, "no app data file write but the recent list");
}
