//! Shared test support: a fixture project with a bare origin, the primary's directories around it (ops root, agent
//! home, user config dir, a stand-in real home), an executor's clone and home outside all of them, and a context
//! whose git calls run under the fixture's hermetic environment (build plan §1.6).
//!
//! The context's environment is built with `EnvFacts::from_vars`; nothing reads the process environment. The
//! executor CLI is `fake-exec`, found with `caster_testkit::built_bin` (the acceptance builds it first).

#![allow(dead_code)]

use caster_contracts::config::UserExecutor;
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::{ActKind, Event, OwnerAct, Provenance, Role, Source, TtyProvenance};
use caster_core::config::Project;
use caster_exec::{ExecEnv, InstallOpts, Resolved};
use caster_io::ledger::{Filter, Ledger};
use caster_op::fakes;
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts, ProjectHandle};
use caster_testkit::FixtureRepo;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The executor every test configures.
pub const EXEC: &str = "kimi";

/// The slice every test runs.
pub const ID: &str = "G1-S1";

/// The committed project config: no private-origin check, one allowed executor.
pub const CONFIG: &str = "schema = 1\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n\n\
                          [gate]\nverify = \"echo verify\"\n\n[executors.kimi]\nenabled = true\n";

/// The primary's own files, which the executor's sparse tree must hide, and the files it must show.
pub const PRIMARY_FILES: &[(&str, &str)] = &[
    ("CLAUDE.md", "@AGENTS.md\n"),
    (".claude/settings.json", "{}\n"),
    ("docs/process/STATUS.md", "# Status\n"),
    (".caster/notes.txt", "primary only\n"),
];

pub const SHARED_FILES: &[(&str, &str)] = &[
    (
        "AGENTS.md",
        "# Agents\n\nWork in small commits and keep the tests green.\n",
    ),
    ("src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n"),
    ("docs/guide.md", "# Guide\n\nHow the library is used.\n"),
    (".caster/hooks/pre-push", "#!/bin/sh\nexit 1\n"),
];

/// A fixture project and the directories around it.
pub struct World {
    pub repo: FixtureRepo,
    /// `<scratch>/opsroot`: the user config's `ops.root`.
    pub ops_root: PathBuf,
    /// `<ops_root>/fixture`.
    pub ops: PathBuf,
    /// A stand-in for the user's real home: `HOME` and `USERPROFILE` of the primary.
    pub real_home: PathBuf,
    /// The agent home, inside the real home.
    pub agent_home: PathBuf,
    /// The user config file (its directory is a leak term).
    pub user_file: PathBuf,
    /// The executor's clone.
    pub clone: PathBuf,
    /// The executor's isolated home.
    pub home: PathBuf,
    /// The `fake-exec` binary.
    pub fake_exec: PathBuf,
    /// The directory of the `git` this test process resolves, the only entry of the primary's PATH.
    pub git_dir: PathBuf,
}

impl World {
    /// The fixture: the config, the brief of [`ID`], the primary's and the shared files, pushed to the origin.
    pub fn new() -> Self {
        Self::with_files(&[])
    }

    /// [`World::new`] with `extra` committed beside the shared files.
    pub fn with_files(extra: &[(&str, &str)]) -> Self {
        let repo = FixtureRepo::new("main").config(CONFIG).brief(ID);
        for (path, text) in PRIMARY_FILES.iter().chain(SHARED_FILES).chain(extra) {
            repo.write(path, text);
            repo.git(&["add", "--", path]);
        }
        let repo = repo.commit("Add the project files", &[]).push();
        let scratch = repo.scratch().to_path_buf();
        let ops_root = scratch.join("opsroot");
        let real_home = scratch.join("realhome");
        let agent_home = real_home.join(".agent-home");
        let user_file = scratch.join("userconf").join("caster").join("config.toml");
        for d in [&ops_root, &agent_home] {
            std::fs::create_dir_all(d).unwrap();
        }
        let git = which::which("git").expect("git is on this machine's PATH");
        let git_dir = git.parent().unwrap().to_path_buf();
        Self {
            ops: ops_root.join("fixture"),
            ops_root,
            real_home,
            agent_home,
            user_file,
            clone: scratch.join("exec").join("clone"),
            home: scratch.join("exec").join("home"),
            fake_exec: caster_testkit::built_bin("fake-exec"),
            git_dir,
            repo,
        }
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// Commits `files` on the integration branch and pushes it.
    pub fn commit(self, subject: &str, files: &[(&str, &str)]) -> Self {
        for (path, text) in files {
            self.repo.write(path, text);
            self.repo.git(&["add", "--", path]);
        }
        let repo = self.repo.commit(subject, &[]).push();
        Self { repo, ..self }
    }

    /// The primary's environment: the fixture's hermetic git variables, the stand-in real home, a PATH holding
    /// only git's directory, and `extra`.
    pub fn vars(&self, extra: &[(&str, &str)]) -> BTreeMap<String, String> {
        let mut vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        let home = self.real_home.to_string_lossy().into_owned();
        vars.insert("HOME".into(), home.clone());
        vars.insert("USERPROFILE".into(), home);
        vars.insert("PATH".into(), self.git_dir.to_string_lossy().into_owned());
        if cfg!(windows) {
            vars.insert("SYSTEMROOT".into(), r"C:\Windows".into());
        }
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        vars
    }

    /// The machine entry of [`EXEC`]: `fake-exec` as its CLI, `env_pass` as given.
    pub fn entry(&self, env_pass: &[&str]) -> UserExecutor {
        let mut e = UserExecutor::default();
        e.name = EXEC.into();
        e.kind = "kimi".into();
        e.project = "fixture".into();
        e.clone = self.clone.to_string_lossy().into_owned();
        e.home = self.home.to_string_lossy().into_owned();
        e.cli = self.fake_exec.to_string_lossy().into_owned();
        e.quota = false;
        e.path_extra = vec![self.git_dir.to_string_lossy().into_owned()];
        e.env_pass = env_pass.iter().map(|s| (*s).to_string()).collect();
        e
    }

    /// A context at the main root with the committed config, every capability and the machine entry.
    pub fn ctx(&self) -> Ctx {
        self.ctx_with(&[], &[])
    }

    /// [`World::ctx`] with extra variables and `env_pass` names.
    pub fn ctx_with(&self, extra: &[(&str, &str)], env_pass: &[&str]) -> Ctx {
        let mut ctx = fakes::ctx(self.root());
        ctx.env = EnvFacts::from_vars(self.vars(extra), false, false);
        ctx.caps = Capabilities::all();
        let p = Project::load(&self.root().join("caster.toml")).expect("the fixture caster.toml loads");
        ctx.project = Some(ProjectHandle::new(
            p.cfg,
            ConfigSource::MainRoot,
            p.root,
            p.main_root,
            self.ops.clone(),
        ));
        ctx.user.ops.root = self.ops_root.to_string_lossy().into_owned();
        ctx.user.executors = vec![self.entry(env_pass)];
        ctx.user_file = Some(self.user_file.clone());
        ctx.claude_home = Some(self.agent_home.clone());
        ctx
    }

    /// The executor as the ops resolve it.
    pub fn resolved(&self, ctx: &Ctx) -> Resolved {
        caster_exec::resolve(ctx, EXEC).expect("the fixture executor resolves")
    }

    pub fn env(&self, ctx: &Ctx) -> ExecEnv {
        self.resolved(ctx).env
    }

    /// Clones and installs the executor, with `fake-exec` standing in for the guard binary.
    pub fn prepare(&self, ctx: &Ctx) -> Resolved {
        let r = self.resolved(ctx);
        caster_exec::clone_for(ctx, &r.env).expect("the clone is made");
        caster_exec::install(ctx, &r, &self.install_opts()).expect("the executor installs");
        r
    }

    pub fn install_opts(&self) -> InstallOpts {
        let mut o = InstallOpts::default();
        o.guard_bin = Some(self.fake_exec.clone());
        o
    }

    /// A run request for [`ID`].
    pub fn request(&self, env: ExecEnv) -> caster_exec::RunRequest {
        let mut req = caster_exec::RunRequest::default();
        req.env = env;
        req.id = slice_id();
        req.timeout = std::time::Duration::from_secs(120);
        req
    }

    /// `<ops>/runs/<EXEC>/`.
    pub fn runs(&self) -> PathBuf {
        self.ops.join("runs").join(EXEC)
    }

    /// Runs git in the clone under the fixture's hermetic environment and returns trimmed stdout.
    pub fn clone_git(&self, args: &[&str]) -> String {
        let out = self
            .repo
            .git_env()
            .git(&self.clone)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Appends an owner act with a terminal provenance.
    pub fn owner_act(&self, kind: ActKind) {
        let mut act = OwnerAct::default();
        act.act = kind;
        act.reason = Some("a pause".into());
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(fakes::epoch(), Event::OwnerAct(act), Source::cli("owner", Role::Owner))
            .unwrap();
    }

    /// The ledger's event kinds, in order.
    pub fn kinds(&self) -> Vec<&'static str> {
        Ledger::open(&self.ops)
            .unwrap()
            .read(&Filter::default())
            .unwrap()
            .iter()
            .map(|l| l.event.kind())
            .collect()
    }
}

/// [`ID`] as a slice ID.
pub fn slice_id() -> SliceId {
    SliceId::new(ID, "G1", Some("S1".into()))
}

/// A path as the leak lint compares it: lowercase, forward slashes.
pub fn norm(p: &Path) -> String {
    norm_text(&p.to_string_lossy())
}

/// A text with paths compared loosely: lowercase, backslashes (JSON-escaped or not) as single slashes.
pub fn norm_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut slash = false;
    for c in s.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' && slash {
            continue;
        }
        slash = c == '/';
        out.extend(c.to_lowercase());
    }
    out
}

/// Whether `text` names the path `p`, in any spelling.
pub fn names(text: &str, p: &Path) -> bool {
    norm_text(text).contains(&norm(p))
}
