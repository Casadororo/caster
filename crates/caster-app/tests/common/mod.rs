//! Shared support for the app's tests: the app state built over the shared golden world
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

/// Lists the world's repository in its user config as `[projects.demo]`, once: a launch opens only a listed
/// project (docs/design/app.md §11.6).
pub fn ensure_listed(world: &StatusDemo) {
    let text = std::fs::read_to_string(&world.user_file).unwrap_or_default();
    if !text.contains("[projects.demo]") {
        world.list_projects(&[]);
    }
}

/// The app state for `launch` over `world`; a launch that names a project finds the world's repository listed.
pub fn core_for(world: &StatusDemo, launch: LaunchOpts) -> AppCore {
    if launch.project_dir.is_some() || launch.project_id.is_some() {
        ensure_listed(world);
    }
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

/// Commands and argument names in a `generate_handler!` invocation, ignoring comments and whitespace.
pub fn handler_macro(src: &str) -> Vec<(String, Vec<String>)> {
    let mut clean = String::new();
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    clean.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
            clean.push(' ');
        } else {
            clean.push(c);
        }
    }
    let list = clean
        .split_once("generate_handler!")
        .and_then(|(_, r)| r.trim_start().strip_prefix('['))
        .and_then(|r| r.split_once(']'))
        .map(|(l, _)| l)
        .expect("generate_handler! invocation");
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut depth = 0;
    for c in list.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => entries.push(std::mem::take(&mut current)),
            _ => {}
        }
        if !matches!(c, ',' if depth == 0) {
            current.push(c);
        }
    }
    entries.push(current);
    entries
        .iter()
        .filter_map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let (name, args) = entry.split_once('(').expect("command arguments");
            let args = args
                .trim_end()
                .strip_suffix(')')
                .expect("closing parenthesis")
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .collect();
            Some((name.trim().to_string(), args))
        })
        .collect()
}

/// A value as JSON.
pub fn json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("serialises")
}

/// The acts' world: the golden world's repository with a second owner gate, `first`, that covers only the merged
/// G1-S1 (so it is ready for sign-off), and the same isolated machine around it.
pub fn acts_world() -> StatusDemo {
    let config = caster_testkit::worlds::STATUS_DEMO_CONFIG.replace(
        "[gate]\nverify = \"echo verify\"",
        "[[owner_gates]]\nname = \"first\"\ncovers = [\"G1-S1\"]\n\n[gate]\nverify = \"echo verify\"",
    );
    let repo = caster_testkit::FixtureRepo::new("main")
        .config(&config)
        .plan("G1", &["G1-S1", "G1-S2", "G1-S3"])
        .plan("G2", &["G2-S1"])
        .brief("G1-S1")
        .lane("G1-S1", &[("src/a.txt", "a\n")])
        .merge("G1-S1")
        .brief("G1-S2")
        .brief("G2-S1");
    world_of(repo)
}

/// `repo` in the golden world's isolated machine: the Claude home and the ops root under its scratch dir, quotas off.
pub fn world_of(repo: caster_testkit::FixtureRepo) -> StatusDemo {
    let s = repo.scratch().to_path_buf();
    for d in ["home", "appdata", "localdata", "agent", "opsroot", "userconf"] {
        std::fs::create_dir_all(s.join(d)).expect("a world dir");
    }
    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let user_file = s.join("userconf").join("config.toml");
    let text = format!(
        "schema = 1\n\n[claude]\nhome = '{}'\ncli = 'caster-test-no-claude'\n\n[ops]\nroot = '{}'\n\n\
         [quota]\nclaude = false\n",
        fwd(&s.join("agent")),
        fwd(&s.join("opsroot")),
    );
    std::fs::write(&user_file, text).expect("write the user config");
    StatusDemo { repo, user_file }
}

/// The app state for acts over `world`: started as `caster-app -C <repo>` after the ancestor walk (none found), with
/// `facts` as the owner check's facts.
pub fn act_core(world: &StatusDemo, facts: &OwnerFacts) -> AppCore {
    ensure_listed(world);
    let paths = AppPaths::at(world.scratch().join("app-data"));
    let env = world.env_facts().with_ancestry(None);
    AppCore::new(launch_c(world), env, paths, facts).expect("the app state builds")
}

/// The app state of a plain start (`caster-app` from the Start menu): no project named, so the window opens on the
/// launcher (docs/design/app.md §11.1), with `facts` as the owner check's facts and no agent ancestor.
pub fn launcher_core(world: &StatusDemo, facts: &OwnerFacts) -> AppCore {
    let paths = AppPaths::at(world.scratch().join("app-data"));
    let launch = LaunchOpts {
        data_dir: Some(world.scratch().join("app-data")),
        ..LaunchOpts::default()
    };
    let env = world.env_facts().with_ancestry(None);
    AppCore::new(launch, env, paths, facts).expect("the app state builds")
}

/// A fixed session list.
pub struct FixedSessions(pub Vec<caster_contracts::session::SessionInfo>);

impl caster_op::SessionSource for FixedSessions {
    fn sessions(
        &self,
        _all: bool,
    ) -> Result<Vec<caster_contracts::session::SessionInfo>, caster_contracts::CasterError> {
        Ok(self.0.clone())
    }

    fn subagents(
        &self,
        _: &str,
    ) -> Result<Vec<caster_contracts::session::SubagentInfo>, caster_contracts::CasterError> {
        Ok(Vec::new())
    }
}

/// A live orchestrator session in `repo`, short ID `a3f9c2`.
pub fn orchestrator(repo: &Path) -> caster_contracts::session::SessionInfo {
    let mut s = caster_contracts::session::SessionInfo::default();
    s.session_id = "a3f9c2aa-0000-4000-8000-000000000001".into();
    s.short_id = "a3f9c2".into();
    s.name = "main".into();
    s.cwd = repo.to_string_lossy().into_owned();
    s.state = "working".into();
    s.live = true;
    s
}

/// The project's ops dir, as the CLI's context finds it.
pub fn ops_dir(world: &StatusDemo) -> PathBuf {
    let mut opts = caster_op::GlobalOpts::default();
    opts.json = true;
    opts.project = Some(world.root().to_path_buf());
    let ctx = caster::app_context(&opts, world.env_facts()).expect("a CLI context");
    ctx.project.expect("the project").ops_dir
}

/// Every `owner.act` line of the project's ledger.
pub fn owner_acts(world: &StatusDemo) -> Vec<caster_contracts::ledger::LedgerLine> {
    let mut f = caster_io::ledger::Filter::default();
    f.kinds = vec!["owner.act".into()];
    caster_io::ledger::Ledger::open(&ops_dir(world))
        .expect("the ledger")
        .read(&f)
        .expect("the ledger reads")
}
