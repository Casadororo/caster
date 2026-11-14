//! Shared test support: a fixture repository with a bare origin, an ops dir beside it, and a context whose git
//! calls run under the fixture's hermetic environment (build plan §1.6). Tests never read the process environment:
//! every context is built from `EnvFacts::from_vars`.

#![allow(dead_code)]

use caster_contracts::flow::{GateMode, GateRecord, GateResult};
use caster_contracts::input::SliceExplainInput;
use caster_contracts::ledger::{ActKind, Event, LedgerLine, OwnerAct, Provenance, Role, Source, TtyProvenance};
use caster_contracts::state::{Flag, Stage, StageExplain};
use caster_core::config::Project;
use caster_io::gatelog;
use caster_io::ledger::{Filter, Ledger};
use caster_op::fakes;
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts, Op, ProjectHandle, RenderOpts, RenderText};
use caster_state::SliceExplainOp;
use caster_testkit::FixtureRepo;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The verify command of every fixture config.
pub const VERIFY: &str = "echo verify";

/// A complete `caster.toml` with `rest` appended.
pub fn config(rest: &str) -> String {
    format!("schema = 1\n\n[project]\nid = \"fixture\"\n\n[gate]\nverify = \"{VERIFY}\"\n\n{rest}\n")
}

/// A fixture repository with the default config committed.
pub fn repo() -> FixtureRepo {
    FixtureRepo::new("main").config(&config(""))
}

/// A fixture repository and the ops dir beside it.
pub struct World {
    pub repo: FixtureRepo,
    pub ops: PathBuf,
}

impl World {
    pub fn new(repo: FixtureRepo) -> Self {
        let ops = repo.scratch().join("ops");
        Self { repo, ops }
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The fixture's hermetic git variables plus `extra`, with the given terminals.
    pub fn env(&self, extra: &[(&str, &str)], tty: bool) -> EnvFacts {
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
        EnvFacts::from_vars(vars, tty, tty)
    }

    /// A context at the main root with the committed config and every capability.
    pub fn ctx(&self) -> Ctx {
        let mut ctx = self.base_ctx(self.env(&[], false));
        ctx.caps = Capabilities::all();
        ctx
    }

    /// A context whose capabilities follow `env`, as the CLI computes them.
    pub fn ctx_for(&self, env: EnvFacts) -> Ctx {
        let mut ctx = self.base_ctx(env);
        ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
        ctx
    }

    fn base_ctx(&self, env: EnvFacts) -> Ctx {
        let mut ctx = fakes::ctx(self.root());
        ctx.env = env;
        // The quota cache and the default ops root stay under the fixture's scratch dir.
        ctx.user.ops.root = self.repo.scratch().join("ops-root").to_string_lossy().into_owned();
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

    /// The fixed time of the test clock.
    pub fn now(&self) -> DateTime<Utc> {
        fakes::epoch()
    }

    pub fn ledger(&self) -> Vec<LedgerLine> {
        Ledger::open(&self.ops).unwrap().read(&Filter::default()).unwrap()
    }

    /// Appends `event` to the ledger `minutes` after the test clock's epoch.
    pub fn event(&self, minutes: i64, event: Event) {
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(
                self.now() + Duration::minutes(minutes),
                event,
                Source::cli("test", Role::Orchestrator),
            )
            .unwrap();
    }

    /// An owner act with a TTY provenance.
    pub fn owner_act(&self, minutes: i64, mut act: OwnerAct) {
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(
                self.now() + Duration::minutes(minutes),
                Event::OwnerAct(act),
                Source::cli("owner", Role::Owner),
            )
            .unwrap();
    }

    pub fn act(kind: ActKind) -> OwnerAct {
        let mut a = OwnerAct::default();
        a.act = kind;
        a
    }

    /// A full gate pass for the tree of `rev` with the fixture's verify, as the gate provider records it.
    pub fn gate_pass(&self, rev: &str) {
        let tree = self.repo.git(&["rev-parse", &format!("{rev}^{{tree}}")]);
        let mut r = GateRecord::default();
        r.result = GateResult::Pass;
        r.tree = tree;
        r.mode = GateMode::Full;
        r.seconds = 192;
        r.ts = self.now();
        r.verify_sha8 = gatelog::verify_digest(VERIFY);
        gatelog::append(&self.root().join(".git"), &r).unwrap();
    }

    /// A recorded review of `id` at `sha` with `findings` findings, none decided.
    pub fn review(&self, id: &str, sha: &str, findings: u32) {
        let list: Vec<Value> = (1..=findings)
            .map(|n| {
                json!({"n": n, "severity": if n == 1 { "MUST" } else { "SHOULD" }, "lens": "correctness",
                       "file": format!("src/{n}.rs"), "line": n * 10, "summary": format!("finding {n}"),
                       "evidence": "seen in the diff", "failure_scenario": "a wrong result", "fix": "fix it",
                       "decision": null})
            })
            .collect();
        let review = json!({"id": id, "sha": sha, "reviewer": "sonnet",
            "lenses": [{"name": "correctness", "score": 8}, {"name": "tests", "score": 7}],
            "verdict": if findings == 0 { "merge" } else { "merge_with_fixes" },
            "confirmed": "the change matches the brief",
            "findings": list, "also": []});
        let dir = self.ops.join("reviews");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{}.json", id.to_lowercase())),
            serde_json::to_string_pretty(&review).unwrap(),
        )
        .unwrap();
    }

    /// A run lock for `id` under executor `exec` held by `pid` on this machine.
    pub fn run_lock(&self, exec: &str, id: &str, pid: u32) {
        let dir = self.ops.join("runs").join(exec);
        std::fs::create_dir_all(&dir).unwrap();
        let lock = json!({"pid": pid, "started_at": self.now().to_rfc3339(), "host": ""});
        std::fs::write(dir.join(format!("{id}.lock")), lock.to_string()).unwrap();
    }

    /// Writes the plan file into the work tree, uncommitted (the plan is read from the work tree first).
    pub fn plan_file(&self, toml: &str) {
        let rel = self.repo.project_config().paths.plan.clone();
        self.repo.write(&rel, toml);
    }

    pub fn explain(&self, id: &str) -> StageExplain {
        let mut i = SliceExplainInput::default();
        i.id = id.into();
        SliceExplainOp::run(&self.ctx(), i).expect("slice explain").0
    }

    /// The text of `slice explain`.
    pub fn explain_text(&self, id: &str) -> String {
        let mut i = SliceExplainInput::default();
        i.id = id.into();
        let out = SliceExplainOp::run(&self.ctx(), i).expect("slice explain");
        let mut s = String::new();
        out.render_text(&mut s, &RenderOpts::default());
        s
    }

    pub fn stage(&self, id: &str) -> Stage {
        self.explain(id).stage
    }

    pub fn flags(&self, id: &str) -> Vec<Flag> {
        self.explain(id).flags
    }
}

/// A process ID that no live process holds: a child that has exited.
pub fn dead_pid(repo: &FixtureRepo) -> u32 {
    let mut cmd = repo.git_command();
    cmd.arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().expect("spawn git --version");
    let pid = child.id();
    child.wait().expect("wait for git --version");
    pid
}
