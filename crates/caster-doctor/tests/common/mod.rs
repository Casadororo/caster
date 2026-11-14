//! Shared test support: a fixture repository with a committed `caster.toml`, an ops dir and a data dir beside it,
//! and a context whose git calls run under the fixture's hermetic environment (build plan §1.6).

#![allow(dead_code)]

use caster_contracts::adopt::{CheckResult, CheckStatus, PluginInfo, Scope};
use caster_contracts::config::GateVerify;
use caster_core::config::Project;
use caster_doctor::{Machine, doctor_checks_with};
use caster_op::fakes::{self, FakePlugins};
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts, ProjectHandle};
use caster_testkit::FixtureRepo;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The verify command of the fixture configs.
pub const VERIFY: &str = "echo verify";

/// A complete `caster.toml` with `extra` appended.
pub fn config(extra: &str) -> String {
    format!("schema = 1\n\n[project]\nid = \"fixture\"\n\n[gate]\nverify = \"{VERIFY}\"\n\n{extra}\n")
}

/// The config of most tests: no private-origin check.
pub fn quiet_config() -> String {
    config("[git]\nrequire_private = false\n")
}

/// A fixture repository and the machine around it.
/// The plugin tree hash the fixture contexts carry, as the `caster` lib would fill it.
pub const PLUGIN_TREE: &str = "5a1ad0c4";

pub struct World {
    pub repo: FixtureRepo,
    pub ops: PathBuf,
    pub data: PathBuf,
    pub machine: Machine,
}

impl World {
    /// A fixture repository with `toml` committed as its `caster.toml`.
    pub fn new(toml: &str) -> Self {
        let repo = FixtureRepo::new("main").config(toml);
        let ops = repo.scratch().join("ops");
        let data = repo.scratch().join("data");
        let mut machine = Machine::default();
        machine.data_dir = Some(data.clone());
        machine.exe = Some(repo.scratch().join("bin").join(exe_name("caster")));
        machine.windows = Some(cfg!(windows));
        Self {
            repo,
            ops,
            data,
            machine,
        }
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The fixture's hermetic git variables plus `extra`.
    pub fn env(&self, extra: &[(&str, &str)]) -> EnvFacts {
        let mut vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        EnvFacts::from_vars(vars, false, false)
    }

    /// A context at the work tree with the committed config, every capability, no user config file, fake
    /// providers and this world's doctor checks.
    pub fn ctx(&self) -> Ctx {
        self.ctx_with(&[])
    }

    pub fn ctx_with(&self, extra: &[(&str, &str)]) -> Ctx {
        let mut ctx = fakes::ctx(self.root());
        ctx.plugin_tree = Some(PLUGIN_TREE.to_string());
        ctx.env = self.env(extra);
        ctx.caps = Capabilities::all();
        ctx.user_file = Some(self.repo.scratch().join("user-config.toml"));
        // Anything that falls back to the ops root stays in the scratch dir.
        ctx.user.ops.root = self.repo.scratch().join("ops-root").display().to_string();
        match Project::load(&self.root().join("caster.toml")) {
            Ok(p) => {
                ctx.project = Some(ProjectHandle::new(
                    p.cfg,
                    ConfigSource::MainRoot,
                    p.root,
                    p.main_root,
                    self.ops.clone(),
                ))
            }
            Err(e) => ctx.project_error = Some(e),
        }
        ctx.checks = Arc::new(doctor_checks_with(self.machine.clone()));
        ctx
    }

    /// Runs one doctor check by ID.
    pub fn check(&self, ctx: &Ctx, id: &str) -> CheckResult {
        let c = ctx
            .checks
            .iter()
            .find(|c| c.id() == id)
            .unwrap_or_else(|| panic!("no check {id}"));
        let r = c.run(ctx);
        assert_eq!(r.id, id);
        r
    }

    /// Runs git in the work tree under the fixture's environment.
    pub fn git(&self, args: &[&str]) -> String {
        self.repo.git(args)
    }

    /// Writes a file in the work tree.
    pub fn write(&self, rel: &str, content: &str) {
        self.repo.write(rel, content);
    }

    /// Installs the generated hooks for `verify` under `.caster/hooks` and points `core.hooksPath` at them.
    pub fn install_hooks(&self, verify: &str) {
        let mut c = caster_templates::init_ctx("generic", "fixture").unwrap();
        c.set("gate.verify", json!(verify));
        let sha8 = caster_io::gatelog::verify_digest(&GateVerify::Command(verify.into()).command());
        c.set("gate.verify_sha8", json!(sha8));
        for hook in ["pre-commit", "pre-push"] {
            let text = caster_templates::render(&format!("hooks/{hook}.sh.j2"), &c).unwrap();
            let path = self.root().join(".caster").join("hooks").join(hook);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            make_executable(&path);
        }
        self.git(&["config", "core.hooksPath", ".caster/hooks"]);
    }

    /// Materialises a plugin in the data dir the way `caster setup --plugin local` does: a marketplace manifest
    /// naming `./plugin`, with the repository's agents, and `.mcp.json` and `hooks/hooks.json` whose command is
    /// `command`.
    pub fn materialise_plugin(&self, version: &str, command: &str) -> PathBuf {
        let market = self.data.join("marketplace");
        let plugin = market.join("plugin");
        std::fs::create_dir_all(market.join(".claude-plugin")).unwrap();
        std::fs::create_dir_all(plugin.join("hooks")).unwrap();
        std::fs::create_dir_all(plugin.join("agents")).unwrap();
        std::fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
        let manifest = json!({"name": "caster-local", "owner": {"name": "test"},
            "plugins": [{"name": "caster", "source": "./plugin", "version": version}]});
        std::fs::write(
            market.join(".claude-plugin").join("marketplace.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        std::fs::write(
            plugin.join(".claude-plugin").join("plugin.json"),
            json!({"name": "caster", "version": version}).to_string(),
        )
        .unwrap();
        std::fs::write(
            plugin.join(".mcp.json"),
            json!({"mcpServers": {"team": {"command": command, "args": ["mcp", "serve"]}}}).to_string(),
        )
        .unwrap();
        let hook = |h: &str| json!({"type": "command", "command": command, "args": ["hook", h], "timeout": 5});
        let hooks = json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [hook("pre-tool-use")]}],
            "SessionStart": [{"hooks": [hook("session-start")]}]}});
        std::fs::write(plugin.join("hooks").join("hooks.json"), hooks.to_string()).unwrap();
        let agents = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/agents");
        for e in std::fs::read_dir(&agents).unwrap().flatten() {
            std::fs::copy(e.path(), plugin.join("agents").join(e.file_name())).unwrap();
        }
        plugin
    }
}

/// `name` with this platform's executable extension.
pub fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Writes an empty executable file (a stand-in that is never run).
pub fn fake_exe(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
    make_executable(path);
}

#[cfg(unix)]
pub fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut p = std::fs::metadata(path).unwrap().permissions();
    p.set_mode(0o755);
    std::fs::set_permissions(path, p).unwrap();
}

#[cfg(not(unix))]
pub fn make_executable(_path: &Path) {}

/// The caster plugin as Claude Code would list it.
pub fn plugin_info(version: &str, enabled: bool) -> PluginInfo {
    let mut p = PluginInfo::default();
    p.name = "caster".into();
    p.marketplace = "caster-local".into();
    p.version = version.into();
    p.scope = Scope::Local;
    p.enabled = enabled;
    p
}

/// Fake plugins with the caster plugin installed (or not).
pub fn plugins(installed: Option<PluginInfo>) -> Arc<FakePlugins> {
    Arc::new(FakePlugins::new().with_installed(installed.into_iter().collect()))
}

/// The status and, on failure, the whole result for the assertion message.
pub fn status(r: &CheckResult) -> CheckStatus {
    r.status
}

/// Asserts a status, printing the result when it differs.
#[track_caller]
pub fn assert_status(r: &CheckResult, want: CheckStatus) {
    assert_eq!(r.status, want, "{} gave {:?}: {}\n{:#?}", r.id, r.status, r.message, r);
}

/// The binary's version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
