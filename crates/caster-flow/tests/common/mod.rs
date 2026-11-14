//! Shared test support: a fixture repository with a bare origin, an ops dir beside it, and contexts whose git calls
//! and shell steps run under the fixture's hermetic environment (build plan §1.6).

#![allow(dead_code)]

use caster_contracts::flow::GateRecord;
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::Project;
use caster_core::ids::IdGrammar;
use caster_io::gatelog;
use caster_op::fakes;
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts, ProjectHandle};
use caster_testkit::FixtureRepo;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The verify command of most fixture configs.
pub const VERIFY: &str = "echo verify";

/// The ID most tests build.
pub const ID: &str = "G1-S1";

/// A complete `caster.toml`: `verify` as a TOML value (a quoted string or an array), then `rest`.
pub fn config_with(verify: &str, rest: &str) -> String {
    config_full(verify, "", "", rest)
}

/// A complete `caster.toml` with extra lines in `[git]` and in `[gate]`, then `rest` (other tables).
pub fn config_full(verify: &str, git: &str, gate: &str, rest: &str) -> String {
    format!(
        "schema = 1\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n{git}\n[gate]\nverify = {verify}\n{gate}\n{rest}\n"
    )
}

/// The config of most tests: the verify [`VERIFY`] and one lane setup step.
pub fn config() -> String {
    config_with(&format!("\"{VERIFY}\""), "[lane]\nsetup = [\"echo setup\"]\n")
}

/// A fixture repository and what the ops need around it.
pub struct World {
    pub repo: FixtureRepo,
    pub ops: PathBuf,
}

impl World {
    pub fn new(repo: FixtureRepo) -> Self {
        let ops = repo.scratch().join("ops");
        Self { repo, ops }
    }

    /// A repository on `main` with `cfg` committed.
    pub fn with_config(cfg: &str) -> Self {
        Self::new(FixtureRepo::new("main").config(cfg))
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// `<root>/.git`, the common dir of every worktree of the fixture.
    pub fn common(&self) -> PathBuf {
        self.root().join(".git")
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

    /// A context at the main root with the main root's config.
    pub fn ctx(&self) -> Ctx {
        self.ctx_at(self.root())
    }

    /// A context whose working directory is `cwd` (a lane worktree, say), with the main root's config.
    pub fn ctx_at(&self, cwd: &Path) -> Ctx {
        let mut ctx = fakes::ctx(cwd);
        ctx.env = self.env();
        ctx.caps = Capabilities::all();
        let p = Project::load(&self.root().join("caster.toml")).expect("the fixture caster.toml loads");
        ctx.project = Some(ProjectHandle::new(
            p.cfg,
            ConfigSource::MainRoot,
            p.root,
            p.main_root,
            self.ops.clone(),
        ));
        ctx
    }

    /// A lane worktree for `id` on its lane branch, started at the integration head.
    pub fn worktree(&self, id: &str) -> PathBuf {
        let dir = self.repo.scratch().join(format!("lane-{}", id.to_lowercase()));
        let branch = caster_testkit::lane_branch(id);
        let d = dir.to_string_lossy().into_owned();
        self.repo.git(&["worktree", "add", "-q", "-b", &branch, &d, "main"]);
        dir
    }

    /// Runs git in `dir` under the fixture's environment and returns trimmed stdout. Panics on failure.
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.repo.git_env().git(dir).args(args).output().expect("git spawns");
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The lines of `gate.log`.
    pub fn gate_log(&self) -> Vec<String> {
        std::fs::read_to_string(gatelog::path(&self.common()))
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The records of `gate.log`.
    pub fn gate_records(&self) -> Vec<GateRecord> {
        self.gate_log().iter().filter_map(|l| gatelog::parse_line(l)).collect()
    }
}

/// A slice ID of the default grammar.
pub fn slice(raw: &str) -> SliceId {
    let cfg = caster_contracts::config::ProjectConfig::default();
    IdGrammar::from_cfg(&cfg.ids)
        .expect("the default ID grammar")
        .parse(raw)
        .expect("a slice ID of the default grammar")
}

/// The error code of a result that must fail.
pub fn code<T: std::fmt::Debug>(r: Result<T, CasterError>) -> ErrorCode {
    match r {
        Ok(v) => panic!("expected an error, got {v:?}"),
        Err(e) => e.code,
    }
}

/// The error of a result that must fail.
pub fn err<T: std::fmt::Debug>(r: Result<T, CasterError>) -> CasterError {
    match r {
        Ok(v) => panic!("expected an error, got {v:?}"),
        Err(e) => e,
    }
}

/// Marks a file executable (unix); git for Windows runs any hook file.
pub fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// A brief for `id` whose acceptance block holds `runs` as `run:` lines.
pub fn brief_with_runs(id: &str, runs: &[&str]) -> String {
    let base = caster_testkit::brief_text(id);
    let start = base
        .find("```acceptance\n")
        .expect("the fixture brief has an acceptance block");
    let end = base[start..]
        .find("```\n## ")
        .map(|e| start + e)
        .expect("the block closes");
    let mut block = String::from("```acceptance\n");
    for r in runs {
        block.push_str("run: ");
        block.push_str(r);
        block.push('\n');
    }
    format!("{}{}{}", &base[..start], block, &base[end..])
}
