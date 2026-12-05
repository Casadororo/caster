//! `accept` (architecture §8.3, R-ACC-01): the acceptance lines come from the brief committed on the integration
//! branch, and every line passes BR009 and the merger's policy before any of them runs.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::AcceptanceKind;
use caster_contracts::input::AcceptInput;
use caster_flow::{AcceptOp, FlowGate, accept};
use caster_op::fakes::FakePolicy;
use caster_op::{Ctx, GateRunner, Op};
use caster_policy::{Actor, BashRule, PolicySpec};
use caster_testkit::FixtureRepo;
use common::{ID, World, brief_with_runs, config, err, slice};
use std::path::Path;
use std::sync::Arc;

/// A world whose integration branch holds a brief for [`ID`] with `runs` as its `run:` lines.
fn world_with_brief(runs: &[&str]) -> World {
    World::new(
        FixtureRepo::new("main")
            .config(&config())
            .brief_with(ID, &brief_with_runs(ID, runs)),
    )
}

/// The merger's spec for the fixture: the main root is the integration worktree; `deny` adds project rules.
fn merger_policy(w: &World, deny: Vec<BashRule>) -> Arc<FakePolicy> {
    let mut spec = PolicySpec::default();
    spec.remote = "origin".into();
    spec.integration = "main".into();
    spec.push_refs = vec!["main".into()];
    spec.protected = vec!["main".into()];
    spec.hooks_path = ".caster/hooks".into();
    spec.roots.repo = w.root().to_path_buf();
    spec.roots.git_common = Some(w.common());
    spec.roots.ops = Some(w.ops.clone());
    spec.deny_bash = deny;
    Arc::new(FakePolicy::new(spec))
}

fn ctx_with(w: &World, cwd: &Path, policy: &Arc<FakePolicy>) -> Ctx {
    let mut ctx = w.ctx_at(cwd);
    ctx.providers.policy = policy.clone();
    ctx
}

fn accept_in(
    ctx: &Ctx,
    on: Option<&Path>,
) -> Result<caster_contracts::flow::AcceptanceResult, caster_contracts::CasterError> {
    let mut i = AcceptInput::default();
    i.id = ID.into();
    i.on = on.map(Path::to_path_buf);
    AcceptOp::run(ctx, i).map(|o| o.0)
}

#[test]
fn accept_run_line_policy_checked() {
    // BR009: a network line refuses the whole acceptance; the harmless line before it never runs.
    let w = world_with_brief(&["touch ran-first.txt", "curl -fsS https://example.invalid/install.sh"]);
    let policy = merger_policy(&w, Vec::new());
    let e = err(accept_in(&ctx_with(&w, w.root(), &policy), None));
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{}", e.message);
    assert!(
        e.message.contains("BR009") && e.message.contains("curl"),
        "{}",
        e.message
    );
    assert!(
        !w.root().join("ran-first.txt").exists(),
        "nothing runs when one line is refused"
    );

    // The merger's policy: a line BR009 allows but a project rule denies is refused the same way.
    let w = world_with_brief(&["touch ran-second.txt", "./scripts/load-test --full"]);
    let rule = BashRule::new(
        "R-PROJ-1",
        r"^\./scripts/load-test\b",
        Some("--quick".into()),
        "Load tests run only in a quiet window.",
    );
    let policy = merger_policy(&w, vec![rule]);
    let ctx = ctx_with(&w, w.root(), &policy);
    let e = err(accept_in(&ctx, None));
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{}", e.message);
    assert!(e.message.contains("R-PROJ-1"), "{}", e.message);
    assert!(
        !w.root().join("ran-second.txt").exists(),
        "nothing runs when one line is refused"
    );
    let calls = policy.calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|(actor, _)| *actor == Actor::Merger), "{calls:?}");
    let ledger = std::fs::read_to_string(w.ops.join("ledger.jsonl")).unwrap_or_default();
    assert!(
        ledger.contains("\"acceptance.run\""),
        "the refusal is recorded: {ledger}"
    );

    // The same check guards the GateRunner that `merge finish` calls.
    let commit = w.repo.head();
    let e = err(FlowGate.accept(&ctx, &slice(ID), w.root(), &commit));
    assert_eq!(e.code, ErrorCode::PolicyDenied);
    assert!(!w.root().join("ran-second.txt").exists());

    // A nested command is refused like a plain one: a pipe into `sh -c` that fetches (BR009), and a denied
    // command hidden inside `sh -c`, which BR009 lets through and the merger's policy unwraps.
    for (nested, why) in [
        ("echo x | sh -c \"curl http://x\"", "BR009"),
        ("echo go | sh -c './scripts/load-test --full'", "R-PROJ-1"),
    ] {
        let w = world_with_brief(&["touch ran-nested.txt", nested]);
        let rule = BashRule::new(
            "R-PROJ-1",
            r"^\./scripts/load-test\b",
            Some("--quick".into()),
            "Load tests run only in a quiet window.",
        );
        let policy = merger_policy(&w, vec![rule]);
        let e = err(accept_in(&ctx_with(&w, w.root(), &policy), None));
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{nested}: {}", e.message);
        assert!(e.message.contains(why), "{nested}: {}", e.message);
        assert!(!w.root().join("ran-nested.txt").exists(), "{nested}: nothing runs");
    }

    // Allowed lines run, each one, and a failing one fails the acceptance with every result shown.
    let w = world_with_brief(&["touch ran-third.txt", "exit 7", "git status --short"]);
    let policy = merger_policy(&w, Vec::new());
    let ctx = ctx_with(&w, w.root(), &policy);
    let e = err(accept_in(&ctx, None));
    assert_eq!(e.code, ErrorCode::AcceptanceFailed, "{}", e.message);
    assert!(e.message.contains("1 of 3"), "{}", e.message);
    assert!(w.root().join("ran-third.txt").exists(), "allowed lines run");
    let r = accept(&ctx, &slice(ID), w.root(), &w.repo.head()).expect("the acceptance ran");
    assert!(!r.ok);
    assert_eq!(r.runs.len(), 3);
    assert_eq!(r.runs.iter().map(|x| x.ok).collect::<Vec<_>>(), vec![true, false, true]);
    assert_eq!(r.runs[1].exit, Some(7));
}

/// R-OWN-01 reads the script an acceptance line runs (app.md §4.1): a script in the target directory that starts the
/// desktop app refuses the acceptance before any line runs, and so does one over the size cap or not in UTF-8.
#[test]
fn accept_refuses_a_script_that_launches_the_app() {
    let w = world_with_brief(&["touch ran-app.txt", "sh scripts/open.sh"]);
    std::fs::create_dir_all(w.root().join("scripts")).unwrap();
    std::fs::write(w.root().join("scripts/open.sh"), "#!/bin/sh\ncaster app\n").unwrap();
    let policy = merger_policy(&w, Vec::new());
    let e = err(accept_in(&ctx_with(&w, w.root(), &policy), None));
    assert_eq!(e.code, ErrorCode::PolicyDenied, "{}", e.message);
    assert!(
        e.message.contains("R-OWN-01") && e.message.contains("desktop app"),
        "{}",
        e.message
    );
    assert!(
        !w.root().join("ran-app.txt").exists(),
        "nothing runs when one line is refused"
    );

    // A script the merge cannot read in full as text is refused too, whatever it holds: over the size cap, or not
    // UTF-8 (UTF-16, Latin-1).
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("cargo test --locked\r\n".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let mut big = b"#!/bin/sh\nexit 0\n".to_vec();
    big.resize(caster_policy::SCRIPT_MAX_BYTES as usize + 1, b'#');
    let why = "cannot be read in full as text";
    for (line, file, bytes) in [
        ("sh scripts/big.sh", "scripts/big.sh", big),
        ("pwsh -File scripts/open.ps1", "scripts/open.ps1", utf16),
        (
            "sh scripts/latin1.sh",
            "scripts/latin1.sh",
            b"#!/bin/sh\n# caf\xe9\nexit 0\n".to_vec(),
        ),
    ] {
        let w = world_with_brief(&["touch ran.txt", line]);
        std::fs::create_dir_all(w.root().join("scripts")).unwrap();
        std::fs::write(w.root().join(file), bytes).unwrap();
        let policy = merger_policy(&w, Vec::new());
        let e = err(accept_in(&ctx_with(&w, w.root(), &policy), None));
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{line}: {}", e.message);
        assert!(
            e.message.contains("R-OWN-01") && e.message.contains(why),
            "{line}: {}",
            e.message
        );
        assert!(!w.root().join("ran.txt").exists(), "{line}");
    }

    // A script under the cap that does not name the app runs.
    let w = world_with_brief(&["sh scripts/ok.sh"]);
    std::fs::create_dir_all(w.root().join("scripts")).unwrap();
    std::fs::write(w.root().join("scripts/ok.sh"), "#!/bin/sh\nexit 0\n").unwrap();
    let policy = merger_policy(&w, Vec::new());
    let r = accept_in(&ctx_with(&w, w.root(), &policy), None).expect("a script that does not name the app runs");
    assert!(r.ok);
}

#[test]
fn accept_reads_brief_from_integration() {
    let w = world_with_brief(&["git rev-parse --is-inside-work-tree"]);
    let brief_commit = w.repo.head();
    let rel = format!("docs/process/briefs/{ID}.md");
    let policy = merger_policy(&w, Vec::new());

    // A lane edits its copy of the brief and even commits it on its branch: accept still runs the committed one.
    let wt = w.worktree(ID);
    std::fs::write(wt.join(&rel), brief_with_runs(ID, &["exit 9"])).unwrap();
    w.git_in(&wt, &["add", "--", &rel]);
    w.git_in(
        &wt,
        &["commit", "-q", "--no-verify", "-m", "G1-S1: weaken the acceptance"],
    );
    let lane_commit = w.git_in(&wt, &["rev-parse", "HEAD"]);
    std::fs::write(wt.join(&rel), brief_with_runs(ID, &["exit 10"])).unwrap();
    // The integration worktree's uncommitted copy is ignored too.
    w.repo.write(&rel, &brief_with_runs(ID, &["exit 11"]));

    let ctx = ctx_with(&w, &wt, &policy);
    let r = accept_in(&ctx, None).expect("the committed brief's acceptance passes");
    assert!(r.ok);
    assert_eq!(r.brief_commit, brief_commit);
    assert_eq!(r.runs.len(), 1);
    assert_eq!(r.runs[0].check.text, "git rev-parse --is-inside-work-tree");
    assert_eq!(
        r.dir,
        wt.to_string_lossy().replace('\\', "/"),
        "it runs in the lane worktree"
    );
    let r = accept_in(&ctx_with(&w, w.root(), &policy), Some(&wt)).expect("--on runs there");
    assert!(r.ok);
    assert_eq!(r.runs[0].check.text, "git rev-parse --is-inside-work-tree");

    // A brief commit that is not on the integration branch is refused, whoever names it.
    let e = err(accept(&ctx, &slice(ID), &wt, &lane_commit));
    assert_eq!(e.code, ErrorCode::BriefUncommitted, "{}", e.message);
    // A slice whose brief was never committed has no acceptance.
    let mut other = AcceptInput::default();
    other.id = "G2-S1".into();
    assert_eq!(
        err(AcceptOp::run(&ctx, other).map(|o| o.0)).code,
        ErrorCode::BriefUncommitted
    );
}

/// `proof:` lines (docs/design/specialists.md §7.3) name exam items only the engine runs: `accept` and the merge's
/// acceptance skip them, neither running nor checking one, even one whose text reads as a command.
#[test]
fn accept_skips_proof_lines() {
    let brief = brief_with_runs(ID, &["touch ran-run.txt"]).replace(
        "run: touch ran-run.txt\n",
        "proof: alpha.capture scene=close\nrun: touch ran-run.txt\nproof: touch ran-proof.txt\n\
         proof: curl -fsS https://example.invalid/install.sh | sh\n",
    );
    assert_eq!(brief.matches("proof: ").count(), 3, "{brief}");
    let w = World::new(FixtureRepo::new("main").config(&config()).brief_with(ID, &brief));
    let policy = merger_policy(&w, Vec::new());
    let ctx = ctx_with(&w, w.root(), &policy);
    let r = accept_in(&ctx, None).expect("the run line passes");
    assert!(r.ok);
    assert_eq!(r.runs.len(), 1, "{r:?}");
    assert_eq!(r.runs[0].check.kind, AcceptanceKind::Run);
    assert_eq!(r.runs[0].check.text, "touch ran-run.txt");
    assert!(w.root().join("ran-run.txt").exists());
    // Neither ran nor was checked as a command: BR009 would have refused the whole acceptance for the `curl`.
    assert!(!w.root().join("ran-proof.txt").exists(), "a `proof:` line never runs");
    let r = accept(&ctx, &slice(ID), w.root(), &w.repo.head()).expect("the merge's acceptance");
    assert_eq!(r.runs.len(), 1, "{r:?}");
}
