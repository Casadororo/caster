//! Shared test support: a fixture repository, an ops root and a user config beside it, a context whose git calls
//! run under the fixture's hermetic environment (build plan §1.6), and recording plugin and charter-path fakes.

#![allow(dead_code)]

use caster_adopt::{InitOp, RollbackOp, SetupOp, UninstallOp};
use caster_contracts::CasterError;
use caster_contracts::adopt::{InitOutput, RollbackOutput, SetupOutput, TxnPlan, UninstallOutput};
use caster_contracts::input::{
    InitInput, PluginMode, PresetArg, RollbackInput, SetupInput, UninstallInput, UninstallScope,
};
use caster_core::config::Project;
use caster_op::fakes::{self, FakeCharter, FakePlugins};
use caster_op::{Ctx, EnvFacts, Op};
use caster_testkit::FixtureRepo;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A fixture repository and what adoption needs around it.
pub struct World {
    pub repo: FixtureRepo,
    pub ops_root: PathBuf,
    pub user_file: PathBuf,
    pub plugins: Arc<FakePlugins>,
    /// The charter path every context of this world gets: it writes nothing and records its calls.
    pub charter: Arc<FakeCharter>,
}

impl World {
    pub fn new() -> Self {
        Self::with_plugins(FakePlugins::new())
    }

    pub fn with_plugins(plugins: FakePlugins) -> Self {
        let repo = FixtureRepo::new("main");
        let ops_root = repo.scratch().join("ops");
        let user_file = repo.scratch().join("config").join("caster").join("config.toml");
        Self {
            repo,
            ops_root,
            user_file,
            plugins: Arc::new(plugins),
            charter: Arc::new(FakeCharter::new()),
        }
    }

    /// Another repository on the same machine: its own fixture repo, with this world's ops root, user config and
    /// plugins.
    pub fn beside(&self) -> Self {
        Self {
            repo: FixtureRepo::new("main"),
            ops_root: self.ops_root.clone(),
            user_file: self.user_file.clone(),
            plugins: self.plugins.clone(),
            charter: Arc::new(FakeCharter::new()),
        }
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The fixture's hermetic git variables.
    pub fn env(&self) -> EnvFacts {
        let vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        EnvFacts::from_vars(vars, false, false)
    }

    /// A context at the work tree: `--yes`, the scratch ops root and user config, the recording fakes, and the
    /// project when its `caster.toml` loads.
    pub fn ctx(&self) -> Ctx {
        let mut ctx = fakes::ctx(self.root());
        ctx.env = self.env();
        ctx.user.ops.root = self.ops_root.to_string_lossy().into_owned();
        ctx.opts.yes = true;
        ctx.opts.config = Some(self.user_file.clone());
        ctx.providers.plugins = self.plugins.clone();
        ctx.providers.charter = self.charter.clone();
        if let Ok(p) = Project::load(&self.root().join("caster.toml")) {
            ctx.project = Some(p.handle(&ctx.user));
        }
        ctx
    }

    /// A context that shows the plan only (no `--yes`, no terminal).
    pub fn ctx_no_yes(&self) -> Ctx {
        let mut ctx = self.ctx();
        ctx.opts.yes = false;
        ctx
    }

    pub fn init_with(&self, ctx: &Ctx, input: InitInput) -> Result<InitOutput, CasterError> {
        InitOp::run(ctx, input).map(|o| o.0)
    }

    pub fn init(&self, preset: PresetArg) -> InitOutput {
        let mut input = InitInput::default();
        input.preset = preset;
        self.init_with(&self.ctx(), input).expect("init applies")
    }

    pub fn setup(&self, mode: PluginMode, economy: bool) -> Result<SetupOutput, CasterError> {
        let mut input = SetupInput::default();
        input.plugin = mode;
        input.economy = economy;
        SetupOp::run(&self.ctx(), input).map(|o| o.0)
    }

    pub fn uninstall(&self, scope: UninstallScope) -> Result<UninstallOutput, CasterError> {
        let mut input = UninstallInput::default();
        input.scope = scope;
        UninstallOp::run(&self.ctx(), input).map(|o| o.0)
    }

    pub fn rollback(&self, txn: &str) -> Result<RollbackOutput, CasterError> {
        let mut input = RollbackInput::default();
        input.txn = Some(txn.to_string());
        RollbackOp::run(&self.ctx(), input).map(|o| o.0)
    }

    /// Runs git in the work tree (with the fixture's identity); stdout trimmed, or the failure's stderr.
    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        let out = self.repo.git_command().args(args).output().expect("spawn git");
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    /// The repository's local git config value of a key.
    pub fn config(&self, key: &str) -> Option<String> {
        self.git(&["config", "--local", "--get", key]).ok()
    }

    pub fn write(&self, rel: &str, content: &str) {
        self.repo.write(rel, content);
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root().join(rel)).ok()
    }
}

/// Every file under `root` except the `.git` dir, relative with `/`, sorted.
pub fn tree(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            e.path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    out.sort();
    out
}

/// Every file under `root` (except `.git`) with its bytes.
pub fn snapshot_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    tree(root)
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

/// The plan's steps as `<action> <path>[ <git key>]`, without the Windows-only `core.longpaths` step.
pub fn plan_lines(plan: &TxnPlan) -> Vec<String> {
    plan.steps
        .iter()
        .filter(|s| !s.diff.contains("core.longpaths"))
        .map(|s| {
            let action = serde_json::to_value(s.action).unwrap().as_str().unwrap().to_string();
            let key = s
                .diff
                .lines()
                .find_map(|l| l.strip_prefix("@@ ").and_then(|r| r.strip_suffix(" @@")))
                .filter(|_| action == "git_config")
                .map(|k| format!(" {k}"))
                .unwrap_or_default();
            let refused = if s.diff.starts_with("refused:") {
                " (refused)"
            } else {
                ""
            };
            format!("{action} {}{key}{refused}", s.path)
        })
        .collect()
}

/// Text with the crate version replaced, for goldens.
pub fn redact_version(text: &str) -> String {
    text.replace(caster_adopt::CRATE_VERSION, "[version]")
}
