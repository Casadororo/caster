//! The lane ops beyond the main flow (architecture §8.2, §8.3, §16): `lane plan` with `--inline`, `--resume`,
//! `--base` and `--pick`, the `W_OVERLAP` and `W_HOLD` warnings, a charter slice's writes; `lane setup` with link and copy dirs and the hold;
//! `gate run` inside a lane, which stages the lane's tree so `lane commit` reuses the pass; `lane clean --merged`.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::input::{
    GateInstallInput, GateRunInput, LaneCleanInput, LaneCommitInput, LaneListInput, LanePlanInput, LaneSetupInput,
};
use caster_contracts::ledger::{ActKind, Event, OwnerAct, Provenance, Role, Source, TtyProvenance};
use caster_flow::{GateInstallOp, GateRunOp, LaneCleanOp, LaneCommitOp, LaneListOp, LanePlanOp, LaneSetupOp};
use caster_io::ledger::Ledger;
use caster_op::Op;
use caster_testkit::{FixtureRepo, brief_text};
use common::{ID, World, code, config, config_full, err};

fn plan(w: &World, input: LanePlanInput) -> Result<caster_contracts::flow::LanePlan, caster_contracts::CasterError> {
    LanePlanOp::run(&w.ctx(), input).map(|o| o.0)
}

fn plan_input(id: &str) -> LanePlanInput {
    let mut i = LanePlanInput::default();
    i.id = id.into();
    i
}

fn setup(
    w: &World,
    dir: &std::path::Path,
    id: &str,
) -> Result<caster_contracts::flow::LaneSetupOutput, caster_contracts::CasterError> {
    let mut i = LaneSetupInput::default();
    i.id = Some(id.into());
    LaneSetupOp::run(&w.ctx_at(dir), i).map(|o| o.0)
}

fn owner_act(w: &World, act: ActKind, reason: &str) {
    let mut a = OwnerAct::default();
    a.act = act;
    a.reason = Some(reason.into());
    let mut tty = TtyProvenance::default();
    tty.user = "owner".into();
    a.provenance = Some(Provenance::Tty(tty));
    Ledger::open(&w.ops)
        .expect("the ledger opens")
        .append(Event::OwnerAct(a), Source::cli("hold", Role::Owner))
        .expect("the act is recorded");
}

#[test]
fn lane_plan_modes_and_warnings() {
    // G1-S2's brief touches everything under src/, so a running G1-S2 overlaps G1-S1's src/g1-s1.txt.
    let wide = brief_text("G1-S2").replace("touches: src/g1-s2.txt", "touches: src/**");
    let repo = FixtureRepo::new("main")
        .config(&config())
        .brief(ID)
        .brief_with("G1-S2", &wide);
    let w = World::new(repo);
    let head = w.repo.head();

    let p = plan(&w, plan_input(ID)).expect("lane plan");
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.agent, "caster:lane");
    assert!(
        !p.prompt.contains("# Lane contract"),
        "the lane agent carries the contract itself"
    );

    // --inline: general-purpose, with the whole contract for this slice.
    let mut i = plan_input(ID);
    i.inline = true;
    let p = plan(&w, i).expect("lane plan --inline");
    assert_eq!(p.agent, "general-purpose");
    assert!(p.inline);
    assert!(p.prompt.contains("# Lane contract"));
    assert!(
        p.prompt.contains(&format!("caster lane setup --id {ID}")),
        "{}",
        p.prompt
    );
    assert!(p.prompt.contains(&format!("caster lane commit {ID}")), "{}", p.prompt);

    // --base and --pick resolve to commits; a name that is no commit is NOT_FOUND.
    let mut i = plan_input(ID);
    i.base = Some("HEAD~1".into());
    i.picks = vec!["HEAD".into()];
    let p = plan(&w, i).expect("lane plan --base --pick");
    assert_eq!(p.base, w.repo.sha("HEAD~1"));
    assert_eq!(p.picks, vec![head.clone()]);
    assert!(
        p.prompt.lines().next().unwrap().contains(&format!("Picks: {head}")),
        "{}",
        p.prompt
    );
    let mut i = plan_input(ID);
    i.base = Some("no-such-branch".into());
    assert_eq!(code(plan(&w, i)), ErrorCode::NotFound);

    // A running lane whose touches overlap: W_OVERLAP. --resume names its surviving worktree.
    let wt = w.worktree("G1-S2");
    setup(&w, &wt, "G1-S2").expect("lane setup");
    let p = plan(&w, plan_input(ID)).expect("lane plan");
    assert!(
        p.warnings
            .iter()
            .any(|x| x.starts_with("W_OVERLAP") && x.contains("G1-S2")),
        "{:?}",
        p.warnings
    );
    let mut i = plan_input("G1-S2");
    i.resume = Some(wt.clone());
    let p = plan(&w, i).expect("lane plan --resume");
    let wt_slash = wt.to_string_lossy().replace('\\', "/");
    assert_eq!(p.resume.as_deref(), Some(wt_slash.as_str()));
    assert!(
        p.prompt.contains("Resume:") && p.prompt.contains(&wt_slash),
        "{}",
        p.prompt
    );
    let mut i = plan_input("G1-S2");
    i.resume = Some(w.repo.scratch().join("nowhere"));
    assert_eq!(code(plan(&w, i)), ErrorCode::NotFound);

    // A hold: lane plan warns, and lane setup --id refuses until the owner says go.
    owner_act(&w, ActKind::Hold, "quiet window");
    let p = plan(&w, plan_input(ID)).expect("lane plan");
    assert!(
        p.warnings
            .iter()
            .any(|x| x.starts_with("W_HOLD") && x.contains("quiet window")),
        "{:?}",
        p.warnings
    );
    let wt1 = w.worktree(ID);
    let e = err(setup(&w, &wt1, ID));
    assert_eq!(e.code, ErrorCode::HoldActive);
    owner_act(&w, ActKind::Go, "go");
    setup(&w, &wt1, ID).expect("lane setup after go");

    // An unknown or uncommitted slice is BRIEF_UNCOMMITTED; a non-ID is USAGE.
    assert_eq!(code(plan(&w, plan_input("G9-S9"))), ErrorCode::BriefUncommitted);
    assert_eq!(code(plan(&w, plan_input("not an id"))), ErrorCode::Usage);
}

/// A charter slice's plan (specialists §9.3) names the protected globs its engine step may write and the shapes the
/// hooks let through, in the prompt the engine's build step sends: the Head's own and its instrument paths, another
/// specialist's own; a trial slice of the same track gets no such line.
#[test]
fn lane_plan_names_charter_writes_and_their_shapes() {
    let cfg = "schema = 2\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n\n\
               [gate]\nverify = \"echo verify\"\n\n\
               [proof]\ninstrument_paths = [\"tools/proof/**\"]\n\n\
               [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
               [specialists.alpha]\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/guide/**\"]\n";
    let repo = FixtureRepo::new("main")
        .config(cfg)
        .brief("CORE0-S1")
        .brief("DOC0-S1")
        .brief("DOC0-T1");
    let w = World::new(repo);
    let line = |id: &str| -> Option<String> {
        let p = plan(&w, plan_input(id)).unwrap_or_else(|e| panic!("lane plan {id}: {e:?}"));
        p.prompt
            .lines()
            .find(|l| l.starts_with("Charter writes:"))
            .map(str::to_string)
    };
    let head = line("CORE0-S1").expect("the Head's charter slice has the line");
    for want in [
        "`specialists/head/canon/**`",
        "`specialists/head/proof/**`",
        "`tools/proof/**`",
        "with Write/Edit or as the first command of its own Bash call",
        "needs no owner act",
    ] {
        assert!(head.contains(want), "{want}: {head}");
    }
    assert!(!head.contains("`!"), "only the globs it may write: {head}");
    let alpha = line("DOC0-S1").expect("a specialist's charter slice has the line");
    assert!(
        alpha.contains("`specialists/alpha/canon/**`, `specialists/alpha/proof/**` ("),
        "{alpha}"
    );
    assert!(!alpha.contains("tools/proof") && !alpha.contains("head"), "{alpha}");
    assert_eq!(line("DOC0-T1"), None);
    // An inline lane is a general-purpose subagent, which the exemption never covers.
    let mut i = plan_input("CORE0-S1");
    i.inline = true;
    let p = plan(&w, i).expect("lane plan --inline");
    assert!(!p.prompt.contains("Charter writes:"), "{}", p.prompt);
}

#[test]
fn lane_setup_links_and_copies() {
    let cfg = config_full(
        "\"echo verify\"",
        "",
        "",
        "[lane]\nsetup = [\"echo one > setup.out\", \"exit 0\"]\nlink_dirs = [\"cache/store\"]\n\
         copy_dirs = [\"cache/build\"]\n",
    );
    let w = World::with_config(&cfg);
    w.repo.write(".gitignore", "cache/\nsetup.out\n");
    w.repo.git(&["add", ".gitignore"]);
    w.repo.git(&["commit", "-q", "--no-verify", "-m", "ignore caches"]);
    w.repo.write("cache/store/ab/cdef", "immutable\n");
    w.repo.write("cache/build/out.bin", "mutable\n");
    let wt = w.worktree(ID);

    let out = setup(&w, &wt, ID).expect("lane setup");
    assert_eq!(out.linked, vec!["cache/store".to_string()]);
    assert_eq!(out.copied, vec!["cache/build".to_string()]);
    assert_eq!(out.steps.len(), 2);
    assert!(out.steps.iter().all(|s| s.ok));
    assert_eq!(
        std::fs::read_to_string(wt.join("cache/store/ab/cdef")).unwrap(),
        "immutable\n"
    );
    assert_eq!(std::fs::read_to_string(wt.join("setup.out")).unwrap().trim(), "one");
    // The copy is independent of the main tree; the hard link shares the file.
    std::fs::write(wt.join("cache/build/out.bin"), "changed in the lane\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(w.root().join("cache/build/out.bin")).unwrap(),
        "mutable\n"
    );

    // Recorded: lane list names the slice, and the ledger has lane.started once.
    setup(&w, &wt, ID).expect("lane setup again");
    let lanes = LaneListOp::run(&w.ctx(), LaneListInput::default())
        .expect("lane list")
        .0;
    let mine: Vec<_> = lanes.lanes.iter().filter(|l| l.id.as_deref() == Some(ID)).collect();
    assert_eq!(mine.len(), 1, "{:?}", lanes.lanes);
    assert_eq!(mine[0].state, "running");
    let ledger = std::fs::read_to_string(w.ops.join("ledger.jsonl")).unwrap();
    assert_eq!(ledger.matches("\"lane.started\"").count(), 1, "{ledger}");

    // A failing setup step fails with the step and the tail of its output.
    let bad = config_full(
        "\"echo verify\"",
        "",
        "",
        "[lane]\nsetup = [\"echo boom >&2; exit 2\"]\n",
    );
    let w2 = World::with_config(&bad);
    let wt2 = w2.worktree(ID);
    let e = err(setup(&w2, &wt2, ID));
    assert_eq!(e.code, ErrorCode::GateFailed);
    assert!(
        e.message.contains("step 1 of 1") && e.message.contains("boom"),
        "{}",
        e.message
    );
}

/// SP11.b: the engine's launch runs `lane setup` with `no_steps`, which records, links and copies but runs no
/// command, and takes the commands from `lane_setup_commands`, each as `lane setup` runs it, to run as a job.
#[test]
fn lane_setup_without_steps_leaves_its_commands_to_the_engine() {
    let cfg = config_full(
        "\"echo verify\"",
        "",
        "",
        "[lane]\nsetup = [\"echo one > setup.out\", \"exit 0\"]\nlink_dirs = [\"cache/store\"]\n",
    );
    let w = World::with_config(&cfg);
    w.repo.write("cache/store/ab/cdef", "immutable\n");
    let wt = w.worktree(ID);
    let mut i = LaneSetupInput::default();
    i.id = Some(ID.into());
    i.no_steps = true;
    let out = LaneSetupOp::run(&w.ctx_at(&wt), i).expect("lane setup").0;
    assert!(out.steps.is_empty(), "{:?}", out.steps);
    assert_eq!(out.linked, vec!["cache/store".to_string()]);
    assert!(!wt.join("setup.out").exists(), "no command ran");
    let lanes = LaneListOp::run(&w.ctx(), LaneListInput::default())
        .expect("lane list")
        .0;
    assert!(
        lanes
            .lanes
            .iter()
            .any(|l| l.id.as_deref() == Some(ID) && l.state == "running")
    );

    let ctx = w.ctx();
    let cmds = caster_flow::lane_setup_commands(&ctx, &wt).expect("the commands");
    let names: Vec<&str> = cmds.iter().map(|c| c.command.as_str()).collect();
    assert_eq!(names, ["echo one > setup.out", "exit 0"]);
    for c in &cmds {
        assert_eq!(c.argv, ["-c".to_string(), c.command.clone()]);
        assert!(caster_op::same_path(&c.cwd, &wt), "{}", c.cwd.display());
        assert!(c.timeout.as_secs() >= 60);
        assert!(
            c.set.iter().all(|(k, v)| ctx.env.get(k) != Some(v.as_str())),
            "only what the context's environment lacks: {:?}",
            c.set
        );
        assert!(c.remove.iter().any(|k| k == "GIT_DIR"), "{:?}", c.remove);
    }
    let main = caster_flow::lane_setup_commands(&ctx, w.root()).unwrap_err();
    assert_eq!(main.code, ErrorCode::Usage, "{}", main.message);
}

#[test]
fn lane_gate_run_stages_the_commit_tree_and_clean_removes_merged() {
    let w = World::with_config(&config());
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["add", "--all"]);
    w.repo.git(&["commit", "-q", "--no-verify", "-m", "hooks"]);
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let wt = w.worktree(ID);
    setup(&w, &wt, ID).expect("lane setup");

    // gate run in the lane stages every change, so the pass is for the tree lane commit will commit.
    std::fs::write(wt.join("work.txt"), "lane work\n").unwrap();
    let r = GateRunOp::run(&w.ctx_at(&wt), GateRunInput::default())
        .expect("gate run")
        .0
        .record
        .expect("a record");
    assert!(!r.dirty, "the lane's changes were staged first");
    assert_eq!(w.gate_log().len(), 1);
    let mut ci = LaneCommitInput::default();
    ci.id = ID.into();
    ci.summary = "lane work".into();
    let c = LaneCommitOp::run(&w.ctx_at(&wt), ci).expect("lane commit").0;
    assert_eq!(c.gate.as_ref().map(|g| g.tree.as_str()), Some(r.tree.as_str()));
    assert_eq!(w.gate_log().len(), 1, "the commit's hook reused the pass");

    // Merged as one commit naming the lane head: lane clean --merged removes the worktree and its record.
    let head = c.sha.clone();
    w.repo
        .git(&["merge", "-q", "--squash", &caster_testkit::lane_branch(ID)]);
    w.repo.git(&[
        "commit",
        "-q",
        "--no-verify",
        "-m",
        "G1-S1 merged (agent 0000000): lane work",
        "-m",
        &format!("Caster-Slice: {ID}\nCaster-Stage: merge\nCaster-Source: {head}"),
    ]);
    let keep = w.worktree("G1-S2");
    // The merged lane's build cache: lanes.json still has the lane running, but this clean removes its worktree.
    let cache = w.root().join("build").join(ID).join("target");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("blob"), vec![0u8; 300]).unwrap();
    let mut cl = LaneCleanInput::default();
    cl.merged = true;
    let mut plan_ctx = w.ctx();
    plan_ctx.opts.plan = true;
    let planned = LaneCleanOp::run(&plan_ctx, cl.clone()).expect("lane clean --plan").0;
    assert_eq!(planned.removed.len(), 1);
    assert!(wt.is_dir(), "--plan removes nothing");
    assert!(cache.is_dir(), "--plan removes no cache");
    assert_eq!(
        planned
            .caches
            .iter()
            .map(|c| (c.id.as_str(), c.bytes))
            .collect::<Vec<_>>(),
        vec![(ID, 300)],
        "--plan lists the cache of the lane whose worktree it would remove"
    );
    let cleaned = LaneCleanOp::run(&w.ctx(), cl).expect("lane clean").0;
    assert_eq!(cleaned.removed, vec![wt.to_string_lossy().replace('\\', "/")]);
    assert!(!wt.exists());
    assert_eq!(
        cleaned.caches, planned.caches,
        "--plan listed what the real run removed"
    );
    assert_eq!(cleaned.cache_bytes, planned.cache_bytes);
    assert!(!cache.exists());
    assert!(keep.is_dir(), "an unmerged lane stays");
    let lanes = LaneListOp::run(&w.ctx(), LaneListInput::default())
        .expect("lane list")
        .0;
    assert!(
        lanes.lanes.iter().all(|l| l.id.as_deref() != Some(ID)),
        "{:?}",
        lanes.lanes
    );
}

/// `lane clean --merged` removes the build caches of merged slices from the main checkout, and nothing else: not
/// an unmerged slice's (`G1-S10` is not `G1-S1`'s), not one a live lane builds, not one git tracks files in, not a
/// name that is no slice ID. `--plan` lists them with their sizes and removes nothing.
#[test]
fn lane_clean_removes_only_merged_build_caches() {
    let w = World::with_config(&config());
    let build = w.root().join("build");
    let mk = |name: &str, bytes: usize| {
        let d = build.join(name).join("target");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("blob"), vec![0u8; bytes]).unwrap();
    };
    for (name, bytes) in [
        ("G1-S1", 1000),
        ("G1-S1-review", 500),
        ("G1-S10", 100),
        ("G1-S2", 100),
        ("G1-S3", 100),
        ("G1", 100),
        ("notes", 100),
        ("G1-S4", 100),
    ] {
        mk(name, bytes);
    }
    // G1-S4's dir holds a tracked file: it is not a cache.
    w.repo.git(&["add", "-f", "build/G1-S4/target/blob"]);
    w.repo
        .git(&["commit", "-q", "--no-verify", "-m", "a tracked build file"]);
    // Merged: G1-S1, G1-S3 and G1-S4 by merge commits; G1 (a track ID) by nothing.
    for id in ["G1-S1", "G1-S3", "G1-S4"] {
        w.repo.git(&[
            "commit",
            "-q",
            "--allow-empty",
            "--no-verify",
            "-m",
            &format!("{id} merged (agent 0000000): work"),
            "-m",
            &format!("Caster-Slice: {id}\nCaster-Stage: merge"),
        ]);
    }
    // A live lane builds G1-S3 again (its worktree has no work of its own, so it stays).
    let live = w.worktree("G1-S3");
    setup(&w, &live, "G1-S3").expect("lane setup");

    let mut cl = LaneCleanInput::default();
    cl.merged = true;
    let mut plan_ctx = w.ctx();
    plan_ctx.opts.plan = true;
    let planned = LaneCleanOp::run(&plan_ctx, cl.clone()).expect("lane clean --plan").0;
    let paths: Vec<String> = planned.caches.iter().map(|c| c.path.clone()).collect();
    let fwd = |p: std::path::PathBuf| p.to_string_lossy().replace('\\', "/");
    assert_eq!(paths, vec![fwd(build.join("G1-S1")), fwd(build.join("G1-S1-review"))]);
    assert_eq!(
        planned
            .caches
            .iter()
            .map(|c| (c.id.as_str(), c.bytes))
            .collect::<Vec<_>>(),
        vec![("G1-S1", 1000), ("G1-S1", 500)]
    );
    assert_eq!(planned.cache_bytes, 1500);
    assert!(build.join("G1-S1").is_dir(), "--plan removes nothing");

    let cleaned = LaneCleanOp::run(&w.ctx(), cl).expect("lane clean").0;
    assert_eq!(cleaned.caches, planned.caches);
    assert!(cleaned.caches_kept.is_empty(), "{:?}", cleaned.caches_kept);
    assert!(!build.join("G1-S1").exists() && !build.join("G1-S1-review").exists());
    for kept in ["G1-S10", "G1-S2", "G1-S3", "G1", "notes", "G1-S4"] {
        assert!(build.join(kept).join("target").join("blob").is_file(), "{kept} stays");
    }
}
