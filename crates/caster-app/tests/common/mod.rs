//! Shared support for the app's tests: the app state built over the cockpit's golden world
//! (`caster_testkit::worlds::status_demo`, docs/design/app.md §6.1), and the redaction of temp paths, timestamps
//! and versions before a snapshot (architecture §17). Tests never touch the process environment: the world's
//! variables reach the app as `EnvFacts`.

#![allow(dead_code)]

use caster_app::launch::LaunchProof;
use caster_app::owner::OwnerFacts;
use caster_app::paths::AppPaths;
use caster_app::projects::LaunchOpts;
use caster_app::state::AppCore;
use caster_testkit::worlds::{StatusDemo, status_demo};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Owner facts that pass every condition, as after `caster app` from the owner's terminal.
pub fn owner_facts() -> OwnerFacts {
    OwnerFacts {
        agent_markers: Vec::new(),
        agent_ancestor: None,
        confined: false,
        app_version: caster_app::version::APP_VERSION.to_string(),
        cli_version: None,
        launch: LaunchProof::Caster { owner: true },
    }
}

/// A world and the app state over it, started as `caster-app -C <repo> --data-dir <scratch>/app-data`.
pub struct App {
    pub world: StatusDemo,
    pub core: AppCore,
}

impl App {
    pub fn new() -> Self {
        let world = status_demo();
        let core = core_for(&world, launch_c(&world));
        Self { world, core }
    }

    pub fn data_dir(&self) -> PathBuf {
        self.core.paths.root.clone()
    }
}

/// `-C <repo>` with the world's scratch data dir.
pub fn launch_c(world: &StatusDemo) -> LaunchOpts {
    LaunchOpts {
        project_dir: Some(world.root().to_path_buf()),
        data_dir: Some(world.scratch().join("app-data")),
        ..LaunchOpts::default()
    }
}

/// The app state for `launch` over `world`.
pub fn core_for(world: &StatusDemo, launch: LaunchOpts) -> AppCore {
    let paths = AppPaths::at(world.scratch().join("app-data"));
    AppCore::new(launch, world.env_facts(), paths, &owner_facts()).expect("the app state builds")
}

/// Whether a string is an RFC 3339 timestamp.
fn is_time(s: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(s).is_ok()
}

/// Replaces every temp path under `scratch` with `[scratch]` (forward slashes), every timestamp with `[time]`, the
/// git stamp with `[stamp]` and the app's version with `[version]`.
pub fn redact(v: &Value, scratch: &Path) -> Value {
    let canon = std::fs::canonicalize(scratch).unwrap_or_else(|_| scratch.to_path_buf());
    let forms: Vec<String> = [scratch.to_path_buf(), canon]
        .iter()
        .flat_map(|p| {
            let s = p.to_string_lossy().into_owned();
            let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
            [s.clone(), stripped.clone(), stripped.replace('\\', "/")]
        })
        .collect();
    fn walk(v: &Value, forms: &[String]) -> Value {
        match v {
            Value::String(s) if is_time(s) => Value::String("[time]".into()),
            Value::String(s) if s == caster_app::version::APP_VERSION => Value::String("[version]".into()),
            Value::String(s) => {
                let mut out = s.clone();
                for f in forms {
                    if !f.is_empty() {
                        out = out.replace(f.as_str(), "[scratch]");
                    }
                }
                Value::String(out.replace('\\', "/"))
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| walk(x, forms)).collect()),
            // The git stamp hashes refs and file times, so it differs between runs.
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| match (k.as_str(), x) {
                        ("stamp", Value::String(_)) => (k.clone(), Value::String("[stamp]".into())),
                        _ => (k.clone(), walk(x, forms)),
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    walk(v, &forms)
}

/// A value as JSON.
pub fn json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("serialises")
}
