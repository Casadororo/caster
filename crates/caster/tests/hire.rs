//! `caster specialist hire` with the real charter path (SP9.d, docs/design/specialists.md §6.1): caster-adopt's hire
//! act asks caster-state's `CharterOpening` (`StateCharter`, the provider the `caster` lib wires) to record the act
//! and open the preparation slices. Tier-3 crates never depend on each other, so only this crate sees both: the
//! fixture is an adopted project in a temp dir, its contexts built in-process with the owner capability.

use caster_adopt::{AdoptCommitOp, InitOp, SpecialistHireOp};
use caster_contracts::adopt::SpecialistHireOutput;
use caster_contracts::input::{AdoptCommitInput, InitInput, PresetArg, SpecialistHireInput};
use caster_contracts::ledger::{ActKind, Event, LedgerLine, Provenance};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, specialist_of};
use caster_core::owner::charter_opened;
use caster_io::ledger::{Filter, Ledger};
use caster_op::fakes;
use caster_op::{Capabilities, Ctx, EnvFacts, Op};
use caster_testkit::FixtureRepo;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The Head, as an adopted project's `caster.toml` holds it: its charter track is `HQ0`.
const HEAD: &str = "\n[specialists.head]\nname = \"Head\"\nscope = \"Everything no other specialist owns.\"\n\
                    slices = [\"F*\", \"H*\"]\ncharter = \"HQ0\"\nowns = [\"src/core/**\"]\n";

/// The draft's block: a code front on its own charter track, `ALP0`.
const BLOCK: &str = "[specialists.alpha]\nname = \"Alpha\"\nscope = \"One area of the project.\"\n\
                     slices = [\"ALP*\"]\ncharter = \"ALP0\"\nowns = [\"src/alpha/**\"]\n\
                     lenses = [\"correctness\", \"tests\"]\n\n[specialists.alpha.classes]\n\
                     core = { sample = 0.5, paths = [\"src/alpha/core/**\"] }\n";

/// An adopted fixture project whose committed `caster.toml` declares the Head, with an ops root and a user config
/// beside it.
struct Team {
    repo: FixtureRepo,
    ops_root: PathBuf,
    user_file: PathBuf,
}

impl Team {
    fn new() -> Self {
        let repo = FixtureRepo::new("main");
        let ops_root = repo.scratch().join("ops");
        let user_file = repo.scratch().join("config").join("caster").join("config.toml");
        let t = Self {
            repo,
            ops_root,
            user_file,
        };
        let mut init = InitInput::default();
        init.preset = PresetArg::Generic;
        InitOp::run(&t.ctx(), init).expect("init");
        AdoptCommitOp::run(&t.ctx(), AdoptCommitInput::default()).expect("adopt commit");
        let text = t.read("caster.toml");
        t.repo.write(
            "caster.toml",
            &format!("{}{HEAD}", text.replacen("schema = 1", "schema = 2", 1)),
        );
        t.repo.git(&["add", "--", "caster.toml"]);
        t.repo.git(&["commit", "--no-verify", "-q", "-m", "the Head"]);
        t.repo.write("build/hire/alpha/specialist.toml", BLOCK);
        t.repo.write("build/hire/alpha/hire.toml", "template = \"basic\"\n");
        t
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.repo.root().join(rel)).unwrap_or_default()
    }

    /// A context at the work tree with the owner capability, `--yes`, the fixture's hermetic git variables, the
    /// scratch ops root and user config, and the real charter path.
    fn ctx(&self) -> Ctx {
        let vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        let mut ctx = fakes::ctx(self.repo.root());
        ctx.env = EnvFacts::from_vars(vars, false, false);
        ctx.user.ops.root = self.ops_root.to_string_lossy().into_owned();
        ctx.opts.yes = true;
        ctx.opts.config = Some(self.user_file.clone());
        if let Ok(p) = Project::load(&self.repo.root().join("caster.toml")) {
            ctx.project = Some(p.handle(&ctx.user));
        }
        ctx.caps = Capabilities::all();
        ctx.providers.charter = Arc::new(caster_state::charter::StateCharter);
        ctx
    }

    fn hire(&self, ctx: &Ctx) -> Result<SpecialistHireOutput, CasterError> {
        let mut input = SpecialistHireInput::default();
        input.id = "alpha".into();
        SpecialistHireOp::run(ctx, input).map(|o| o.0)
    }

    fn ledger(&self) -> Vec<LedgerLine> {
        let ops = self.ctx().project().expect("project").ops_dir.clone();
        Ledger::open(&ops)
            .and_then(|l| l.read(&Filter::default()))
            .unwrap_or_default()
    }

    fn head(&self) -> String {
        self.repo.git(&["rev-parse", "HEAD"]).trim().to_string()
    }
}

/// The (ID, depends) of each slice.
fn ids(slices: &[caster_contracts::flow::PlannedSlice]) -> Vec<(String, Vec<String>)> {
    slices.iter().map(|s| (s.id.clone(), s.depends.clone())).collect()
}

#[test]
fn hire_opens_preparation_slices() {
    let t = Team::new();
    let start = t.head();
    let before = t.ledger().len();
    let expected: Vec<(String, Vec<String>)> = [
        ("HQ0-S1", vec![]),
        ("ALP0-S1", vec![]),
        ("ALP0-S2", vec!["ALP0-S1"]),
        ("ALP0-S3", vec!["ALP0-S2", "HQ0-S1"]),
        ("ALP0-S4", vec!["ALP0-S3"]),
    ]
    .into_iter()
    .map(|(id, d)| (id.to_string(), d.into_iter().map(str::to_string).collect()))
    .collect();

    // `--plan`: the slices the charter path would open, and nothing written.
    let mut plan_ctx = t.ctx();
    plan_ctx.opts.plan = true;
    let plan = t.hire(&plan_ctx).expect("plan");
    assert!(!plan.recorded && plan.sha.is_empty() && plan.plan_sha.is_empty());
    assert_eq!(ids(&plan.slices), expected);
    assert_eq!(t.head(), start);
    assert_eq!(t.ledger().len(), before);

    let out = t.hire(&t.ctx()).expect("hires");
    assert!(out.recorded && !out.resumed);
    assert_eq!(ids(&out.slices), expected);
    assert_eq!(out.slices[0].title, "Instrument run-checks: tools/proof/run-checks.py");

    // Two commits: the hire's block and directory, then the plan file alone.
    assert_eq!(t.repo.git(&["rev-parse", "HEAD~2"]).trim(), start);
    assert_eq!(t.repo.git(&["rev-parse", "HEAD~1"]).trim(), out.sha);
    assert_eq!(t.head(), out.plan_sha);
    let plan_file = t.ctx().project().expect("project").config.paths.plan.clone();
    assert_eq!(
        t.repo.git(&["show", "--name-only", "--format=", "HEAD"]).trim(),
        plan_file
    );
    assert_eq!(t.repo.git(&["status", "--porcelain"]).trim(), "");
    let planned = plan_slices(&t.read(&plan_file));
    assert_eq!(ids(&planned), expected, "the committed plan");

    // The ledger: the hire act of that commit, then one record per slice naming the act's time; each counts as
    // opened by the owner for its own specialist, as the merge's CHARTER_SCOPE and the hooks resolve it.
    let all = t.ledger();
    let ledger = &all[before..];
    let acts: Vec<(&LedgerLine, &caster_contracts::ledger::OwnerAct)> = ledger
        .iter()
        .filter_map(|l| match &l.event {
            Event::OwnerAct(a) => Some((l, a)),
            _ => None,
        })
        .collect();
    assert_eq!(acts.len(), 1, "{ledger:?}");
    let (act_line, act) = acts[0];
    assert_eq!(act.act, ActKind::Hire);
    assert_eq!(act.specialist.as_deref(), Some("alpha"));
    assert_eq!(act.sha.as_deref(), Some(out.sha.as_str()));
    assert!(matches!(act.provenance, Some(Provenance::Tty(_))), "{act:?}");
    assert_eq!(act_line.src.cli.as_deref(), Some("specialist.hire"));
    assert_eq!(out.act.as_ref(), Some(act));
    let at = serde_json::to_value(act_line.ts).unwrap().as_str().unwrap().to_string();
    let records: Vec<(String, String, String)> = ledger
        .iter()
        .filter_map(|l| match &l.event {
            Event::CharterOpened(c) => Some((c.id.clone(), c.specialist.clone(), c.act.clone())),
            _ => None,
        })
        .collect();
    let cfg = t.ctx().project().expect("project").config.clone();
    assert_eq!(records.len(), 5);
    for ((id, specialist, act_at), (want, _)) in records.iter().zip(&expected) {
        assert_eq!(id, want);
        assert_eq!(act_at, &at);
        assert_eq!(specialist_of(&cfg, id), Some(specialist.as_str()), "{id}");
        assert!(charter_opened(&all, id, specialist), "{id} opened by the hire act");
    }
    assert_eq!(records[0].1, "head");

    // Run again: the act of that commit is recorded, so it is a specialist the project has already.
    let again = t.hire(&t.ctx()).expect_err("hired already");
    assert_eq!(again.code, ErrorCode::TxnConflict, "{again:?}");
    assert_eq!(t.ledger().len(), all.len());
    assert_eq!(t.head(), out.plan_sha);
}

#[test]
fn hire_run_again_after_a_failed_opening_records_the_act_of_its_commit() {
    // The gate passes the hire commit but leaves a plan that does not parse, so the charter path fails after it:
    // the block and the directory are committed, with no act and no record.
    let t = Team::new();
    let before = t.ledger().len();
    let hook = t.repo.root().join(".caster/hooks/pre-commit");
    let gate = std::fs::read(&hook).expect("the gate hook");
    let plan_file = t.ctx().project().expect("project").config.paths.plan.clone();
    std::fs::write(
        &hook,
        format!("#!/bin/sh\nmkdir -p \"$(dirname '{plan_file}')\"\nprintf '[[slice\\n' > '{plan_file}'\nexit 0\n"),
    )
    .expect("a hook that breaks the plan");
    let e = t.hire(&t.ctx()).expect_err("the opening fails");
    assert!(
        e.message.contains("run `caster specialist hire alpha` again"),
        "{}",
        e.message
    );
    let hired = t.head();
    assert!(t.repo.git(&["log", "-1", "--format=%s"]).trim().ends_with("hire alpha"));
    assert_eq!(t.ledger().len(), before, "no act, no record");

    // The gate and the plan put right, the same command records the act of that commit and opens the slices.
    std::fs::write(&hook, gate).expect("the gate hook back");
    std::fs::remove_file(t.repo.root().join(&plan_file)).expect("the broken plan removed");
    let out = t.hire(&t.ctx()).expect("resumes");
    assert!(out.resumed && out.recorded);
    assert_eq!(out.sha, hired);
    assert_eq!(out.slices.len(), 5);
    assert_eq!(
        t.repo.git(&["rev-parse", "HEAD~1"]).trim(),
        hired,
        "the plan commit only"
    );
    let all = t.ledger();
    let hires: Vec<_> = all[before..]
        .iter()
        .filter_map(|l| match &l.event {
            Event::OwnerAct(a) if a.act == ActKind::Hire => Some(a.sha.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(hires, [Some(hired.clone())]);
    for s in &out.slices {
        let cfg = t.ctx().project().expect("project").config.clone();
        let specialist = specialist_of(&cfg, &s.id).expect("a specialist's slice");
        assert!(charter_opened(&all, &s.id, specialist), "{}", s.id);
    }
}

#[test]
fn hire_preparation_the_charter_path_refuses_writes_nothing() {
    // A slice title over a plan step's limit: the charter path, asked without writing first, refuses it before the
    // hire writes or commits anything.
    let t = Team::new();
    t.repo.write(
        "build/hire/alpha/slices.toml",
        &format!("[[slice]]\nid = \"ALP0-S1\"\ntitle = \"{}\"\n", "t".repeat(201)),
    );
    let start = t.head();
    let before = t.ledger().len();
    let toml = t.read("caster.toml");
    let e = t.hire(&t.ctx()).expect_err("a title too long");
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(e.message.contains("200 characters"), "{}", e.message);
    assert_eq!(t.head(), start);
    assert_eq!(t.read("caster.toml"), toml);
    assert!(!t.repo.root().join("specialists").exists());
    assert_eq!(t.ledger().len(), before);
}

/// The slices of a plan text.
fn plan_slices(text: &str) -> Vec<caster_contracts::flow::PlannedSlice> {
    let plan: caster_contracts::flow::Plan = toml::from_str(text).expect("the plan parses");
    plan.slice
}
