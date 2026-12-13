//! The stage table (build plan §3, A2): one fixture repository per stage and per flag, derived from git, the
//! ledger, the gate log and reviews.

mod common;

use caster_contracts::ledger::{ActKind, CutEvent, Event, LaneReported, LaneStalled, LaneStarted};
use caster_contracts::report::{Accepted, LaneReport};
use caster_contracts::state::{Flag, Stage};
use caster_testkit::{FixtureRepo, lane_branch};
use common::{World, config, repo};

const ID: &str = "G1-S1";

fn lane_files() -> Vec<(&'static str, &'static str)> {
    vec![("src/g1-s1.txt", "one line\n")]
}

fn planned() -> FixtureRepo {
    repo().plan("G1", &[ID])
}

fn briefed() -> FixtureRepo {
    planned().brief(ID)
}

fn building() -> FixtureRepo {
    briefed().lane(ID, &lane_files())
}

/// A lane commit with a gate pass for its tree.
fn built() -> World {
    let w = World::new(building());
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    w
}

fn reviewed() -> World {
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 0);
    w
}

fn started(w: &World, minutes: i64) {
    let mut s = LaneStarted::default();
    s.id = Some(ID.into());
    s.agent_id = "a1b2c3d".into();
    s.agent_type = "caster:lane".into();
    s.branch = lane_branch(ID);
    s.worktree = ".claude/worktrees/agent-a1b2c3d".into();
    w.event(minutes, Event::LaneStarted(s));
}

fn reported(w: &World, minutes: i64, accepted: Accepted) {
    let mut report = LaneReport::default();
    report.sha = w.repo.lane_head(ID).unwrap_or_default().to_string();
    report.accepted = accepted;
    let mut r = LaneReported::default();
    r.id = ID.into();
    r.agent_id = Some("a1b2c3d".into());
    r.report = report;
    w.event(minutes, Event::LaneReported(r));
}

#[test]
fn stage_table_one_fixture_per_stage() {
    let cases: Vec<(Stage, World)> = vec![
        (Stage::Planned, World::new(planned())),
        (Stage::Briefed, World::new(briefed())),
        (Stage::Building, World::new(building())),
        (Stage::Built, built()),
        (Stage::Reviewed, reviewed()),
        (Stage::Merged, {
            let w = reviewed();
            World::new(w.repo.merge(ID))
        }),
        (Stage::Pushed, {
            let w = reviewed();
            World::new(w.repo.merge(ID).push())
        }),
        (Stage::SignedOff, {
            let r = FixtureRepo::new("main")
                .config(&config(
                    "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-*\"]\n",
                ))
                .plan("G1", &[ID])
                .brief(ID)
                .lane(ID, &lane_files())
                .merge(ID)
                .push();
            let w = World::new(r);
            let mut act = World::act(ActKind::Signoff);
            act.gate = Some("first-light".into());
            w.owner_act(5, act);
            w
        }),
    ];
    for (want, w) in &cases {
        assert_eq!(w.stage(ID), *want, "{want:?}: {}", w.explain_text(ID));
    }
}

#[test]
fn stage_table_built_also_from_an_accepted_report() {
    let w = World::new(briefed());
    started(&w, 1);
    assert_eq!(
        w.stage(ID),
        Stage::Building,
        "a started lane with no report is building"
    );
    reported(&w, 2, Accepted::Yes);
    assert_eq!(w.stage(ID), Stage::Built);
}

#[test]
fn stage_table_a_signoff_needs_a_merge() {
    let r = FixtureRepo::new("main")
        .config(&config(
            "[[owner_gates]]\nname = \"first-light\"\ncovers = [\"G1-*\"]\n",
        ))
        .plan("G1", &[ID])
        .brief(ID);
    let w = World::new(r);
    let mut act = World::act(ActKind::Signoff);
    act.gate = Some("first-light".into());
    w.owner_act(5, act);
    assert_eq!(w.stage(ID), Stage::Briefed);
}

#[test]
fn flag_held() {
    let w = World::new(briefed());
    w.owner_act(1, World::act(ActKind::Hold));
    assert!(w.flags(ID).contains(&Flag::Held));
    w.owner_act(2, World::act(ActKind::Go));
    assert!(!w.flags(ID).contains(&Flag::Held), "go lifts the hold");
}

#[test]
fn flag_rejected() {
    let w = World::new(building());
    reported(&w, 1, Accepted::No);
    let flags = w.flags(ID);
    assert!(flags.contains(&Flag::Rejected), "{flags:?}");
    assert!(!flags.contains(&Flag::Diagnose), "no diagnosis slice planned");
    assert_eq!(w.stage(ID), Stage::Building, "a rejected report builds nothing");
}

#[test]
fn flag_diagnose() {
    let w = World::new(building());
    w.plan_file(
        "[[slice]]\nid = \"G1-S1\"\ntitle = \"The parser\"\n\n\
         [[slice]]\nid = \"G1-S2\"\ntitle = \"Diagnose the parser failure\"\ndepends = [\"G1-S1\"]\n",
    );
    reported(&w, 1, Accepted::No);
    let flags = w.flags(ID);
    assert!(
        flags.contains(&Flag::Rejected) && flags.contains(&Flag::Diagnose),
        "{flags:?}"
    );
}

#[test]
fn flag_stalled() {
    let w = World::new(building());
    started(&w, 1);
    let mut s = LaneStalled::default();
    s.id = ID.into();
    s.agent_id = "a1b2c3d".into();
    s.idle_min = 31.0;
    w.event(40, Event::LaneStalled(s));
    assert!(w.flags(ID).contains(&Flag::Stalled));
}

#[test]
fn flag_cut() {
    let w = World::new(building());
    started(&w, 1);
    let mut c = CutEvent::default();
    c.error = "usage limit".into();
    c.lanes = vec![ID.into()];
    w.event(10, Event::Cut(c));
    assert!(w.flags(ID).contains(&Flag::Cut));
    reported(&w, 20, Accepted::Yes);
    assert!(!w.flags(ID).contains(&Flag::Cut), "a report after the cut clears it");
}

#[test]
fn flag_undecided() {
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 2);
    assert_eq!(w.stage(ID), Stage::Reviewed);
    assert!(w.flags(ID).contains(&Flag::Undecided));
}

#[test]
fn flag_stale_review() {
    let w = reviewed();
    assert!(!w.flags(ID).contains(&Flag::StaleReview));
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "two lines\nnow\n")]);
    let w = World::new(r);
    let flags = w.flags(ID);
    assert!(flags.contains(&Flag::StaleReview), "{flags:?}");
    assert_eq!(w.stage(ID), Stage::Reviewed, "the old review still counts as evidence");
}

/// Rewrites the review of [`ID`] in the world's ops dir through `edit`.
fn edit_review(w: &World, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = w.ops.join("reviews").join("g1-s1.json");
    let mut review: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut review);
    std::fs::write(&path, review.to_string()).unwrap();
}

/// E3: a review whose fix the engine recorded at the lane's head covers that head: it is not stale. A commit after
/// the fix makes it stale again.
#[test]
fn flag_stale_review_honours_a_recorded_fix() {
    let w = reviewed();
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "two lines\nnow\n")]);
    let w = World::new(r);
    assert!(w.flags(ID).contains(&Flag::StaleReview));
    let head = w.repo.lane_head(ID).unwrap().to_string();
    edit_review(&w, |r| {
        r["fixed"] = serde_json::json!({"sha": head, "step": "20261120-0003-fix-G1-S1"});
    });
    let flags = w.flags(ID);
    assert!(!flags.contains(&Flag::StaleReview), "{flags:?}");
    assert_eq!(w.stage(ID), Stage::Reviewed);
    let r = w.repo.lane(ID, &[("src/g1-s1.txt", "three\n")]);
    let w = World::new(r);
    assert!(w.flags(ID).contains(&Flag::StaleReview), "a commit after the fix");
}

/// E3: the engine's view of a tick names an empty plan, and the slices whose FIX items wait for a fix.
#[test]
fn tick_view_names_an_empty_plan_and_the_slices_to_fix() {
    let w = World::new(repo());
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.plan_empty && !view.plan_pending, "{view:?}");
    let w = built();
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.review(ID, &head, 1);
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(!view.plan_empty && view.to_fix.is_empty(), "undecided: {view:?}");
    edit_review(&w, |r| {
        r["findings"][0]["decision"] = serde_json::json!({"value": "fix", "reason": "Fix it."});
    });
    assert_eq!(caster_state::tick_view(&w.ctx()).unwrap().to_fix, [ID]);
    edit_review(&w, |r| {
        r["fixed"] = serde_json::json!({"sha": head, "step": "20261120-0003-fix-G1-S1"});
    });
    assert!(caster_state::tick_view(&w.ctx()).unwrap().to_fix.is_empty(), "fixed");
}

/// A request act of the owner's: `R<n>` to the Head.
fn request(n: u32) -> caster_contracts::ledger::OwnerAct {
    let mut a = World::act(ActKind::Request);
    a.request = Some(format!("R{n}"));
    a.to = vec!["head".into()];
    a.text = Some(format!("Do thing {n}"));
    a
}

/// Specialists §5.1 (SP8.d): the tick's `requests_open` lists, oldest first, the requests past `[owner]
/// request_grace_s` (60 s here) that no cancel withdrew and no intake outcome of the engine's closed; an outcome line
/// another writer appended closes nothing. The card counts every open request, those inside the grace too.
#[test]
fn tick_view_requests_open_follows_ledger() {
    let w = World::new(repo());
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.requests_open.is_empty(), "{view:?}");
    assert_eq!(caster_state::card(&w.ctx()).unwrap().owner.open_requests, 0);
    w.owner_act(-10, request(1));
    w.owner_act(-9, request(2));
    let mut cancel = World::act(ActKind::Cancel);
    cancel.request = Some("R2".into());
    w.owner_act(-8, cancel);
    w.owner_act(-7, request(3));
    let mut answered = caster_contracts::ledger::RequestAnswered::default();
    answered.request = "R3".into();
    answered.step = "20260101-0001-plan".into();
    answered.summary = "Answered.".into();
    answered.answer = vec!["See docs/.".into()];
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            w.now() - chrono::Duration::minutes(6),
            Event::RequestAnswered(answered.clone()),
            caster_contracts::ledger::Source::engine(),
        )
        .unwrap();
    w.owner_act(-5, request(4));
    answered.request = "R4".into();
    w.event(-4, Event::RequestAnswered(answered));
    w.owner_act(0, request(5));
    w.owner_act(1, request(6));
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert_eq!(view.requests_open, ["R1", "R4"], "{view:?}");
    let card = caster_state::card(&w.ctx()).unwrap();
    assert_eq!(card.owner.open_requests, 4, "R1, R4, R5 and R6");
    assert!(!card.owner.needs_owner, "the engine takes them in");
    let text = caster_state::card_text(&card);
    assert!(text.contains("Requests: 4 open, not yet taken in."), "{text}");
}

#[test]
fn flag_gate_missing() {
    let w = World::new(building());
    assert!(w.flags(ID).contains(&Flag::GateMissing));
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    assert!(!w.flags(ID).contains(&Flag::GateMissing));
}

// The proof (SP13.b, specialists §7.3): `next` ranks a proof for a built slice whose lane head has no receipt for the
// integration head and whose selection runs something, before its review.

/// An exam at the integration head whose one item `alpha.check` is affected by `affected_by`.
fn exam(affected_by: &str) -> String {
    format!(
        "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/check.sh\"\n\
         args = \"{{out}}\"\naffected_by = [\"{affected_by}\"]\n\n[items.\"alpha.check\".threshold.score]\n\
         value = 1.0\ndirection = \"lower_is_tighter\"\n"
    )
}

/// A config (schema 2) with the Head and `alpha`, which owns `src/**`, with `proof` as its `[proof]` section: alpha's
/// exam lints clean against it when `proof` puts its instrument under `[proof] instrument_paths`.
fn team_config(proof: &str) -> String {
    config(&format!(
        "{proof}\n\n[specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n[specialists.alpha]\n\
         slices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"src/**\"]\n"
    ))
    .replacen("schema = 1", "schema = 2", 1)
}

/// The `[proof]` section alpha's exam lints clean under.
const PROOF_PATHS: &str = "[proof]\ninstrument_paths = [\"tools/proof/**\"]";

/// Commits `text` as `alpha`'s exam on the integration branch, the main checkout's branch, with `cfg` as caster.toml:
/// an owner's commit, which no merge lints.
fn owner_commits_exam(w: &World, cfg: &str, text: &str) {
    w.repo.write("caster.toml", cfg);
    w.repo.write("specialists/alpha/proof/exam.toml", text);
    w.repo.git(&["add", "--", "specialists", "caster.toml"]);
    w.repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam\n\nCaster-Stage: owner",
    ]);
}

/// Commits `alpha`'s exam, affected by `affected_by`, on the integration branch, with a config it lints clean under.
fn with_exam(w: &World, affected_by: &str) {
    owner_commits_exam(w, &team_config(PROOF_PATHS), &exam(affected_by));
}

/// The kinds `next` ranks for the slice.
fn ranked(w: &World) -> Vec<caster_contracts::state::ActionKind> {
    caster_state::next(&w.ctx(), 50)
        .unwrap()
        .into_iter()
        .filter(|a| a.id.as_deref() == Some(ID))
        .map(|a| a.kind)
        .collect()
}

#[test]
fn proof_is_ranked_before_review() {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::Receipt;
    use caster_contracts::state::ActionKind;
    let w = built();
    with_exam(&w, "src/**");
    let actions = caster_state::next(&w.ctx(), 50).unwrap();
    let proof = actions
        .iter()
        .find(|a| a.id.as_deref() == Some(ID))
        .expect("an action for the slice");
    assert_eq!(proof.kind, ActionKind::Proof, "{actions:#?}");
    assert!(proof.why.contains("1 proof run, no receipt"), "{}", proof.why);
    assert!(
        proof.do_.cmd.is_none() && proof.do_.tool.is_none(),
        "only the engine runs a proof"
    );
    assert_eq!(ranked(&w), [ActionKind::Proof], "no review before the receipt");

    // A receipt the engine wrote for the pair, backed by its done proof step: the review is due.
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    let due = view.proof.due.get(ID).expect("the proof is due").clone();
    let mut pair = StepProof::default();
    pair.lane_head = due.lane_head.clone();
    pair.integration = view.proof.integration.clone();
    let mut rec = StepRecord::default();
    rec.step = "20260101-0001-proof-G1-S1".into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Done;
    let mut receipt = Receipt::default();
    receipt.id = ID.into();
    receipt.step = rec.step.clone();
    receipt.lane_head = pair.lane_head.clone();
    receipt.integration = pair.integration.clone();
    pair.receipt = caster_state::proof::receipt_digest(&receipt);
    rec.proof = Some(pair.clone());
    // A line with no step record behind it counts for nothing.
    w.event(1, caster_contracts::ledger::Event::ProofRan(receipt.clone()));
    assert_eq!(
        ranked(&w),
        [ActionKind::Proof],
        "an unbacked receipt counts for nothing"
    );
    let path = caster_state::engine::step_path(&w.ops, &rec.step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A line appended under the step's name with other content than the step recorded counts for nothing.
    let mut forged = receipt.clone();
    forged.label = caster_contracts::proof::ReceiptLabel::Passed;
    let mut other = rec.clone();
    other.proof.as_mut().unwrap().receipt = caster_state::proof::receipt_digest(&forged);
    std::fs::write(&path, serde_json::to_string(&other).unwrap()).unwrap();
    assert_eq!(ranked(&w), [ActionKind::Proof], "a line the step did not record");
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    w.event(2, caster_contracts::ledger::Event::ProofRan(forged.clone()));
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.proof.due.is_empty(), "{:#?}", view.proof);
    assert_eq!(
        caster_state::proof::Receipts::index(
            &caster_io::ledger::Ledger::open(&w.ops)
                .unwrap()
                .read(&caster_io::ledger::Filter::default())
                .unwrap(),
            &[rec.clone()]
        )
        .for_pair(ID, &pair.lane_head, &pair.integration)
        .map(|r| r.label),
        Some(receipt.label),
        "the newer forged line does not displace the recorded one"
    );
    assert_eq!(
        ranked(&w),
        [ActionKind::Review],
        "a failed receipt still lets the review run"
    );

    // A new lane commit moves the lane head: the proof is due again, before the review.
    let w = World {
        repo: w.repo.lane(ID, &[("src/g1-s1.txt", "two lines\nnow\n")]),
        ops: w.ops,
    };
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    assert_eq!(ranked(&w), [ActionKind::Proof]);
}

/// Specialists §6.2: the selection `next` and the engine read marks the runs a specialist's own preparation is not
/// held to. In a step `S<n>` of alpha's charter track, the unarmed item of alpha's exam is marked once an owner act
/// opened the slice (the hire's `charter.opened` record), the armed one never; without the record nothing is.
#[test]
fn proof_selection_marks_own_preparation_runs() {
    use caster_contracts::ledger::{CharterOpened, OwnerAct, Provenance, TtyProvenance};
    const PREP: &str = "DOC0-S3";
    let w = World::new(repo().plan("DOC0", &[PREP]).brief(PREP).lane(
        PREP,
        &[(
            "src/doc0-s3.txt",
            "a page
",
        )],
    ));
    let head = w.repo.lane_head(PREP).unwrap().to_string();
    w.gate_pass(&head);
    let unarmed = "
[items.\"alpha.raw\"]
kind = \"judge\"
tier = \"static\"
         instrument = \"tools/proof/check.sh\"
args = \"{out}\"
affected_by = [\"src/**\"]
";
    owner_commits_exam(&w, &team_config(PROOF_PATHS), &format!("{}{unarmed}", exam("src/**")));
    let marks = |w: &World| -> Vec<(String, bool)> {
        let view = caster_state::tick_view(&w.ctx()).unwrap();
        let due = view.proof.due.get(PREP).expect("the proof is due");
        due.selection
            .runs
            .iter()
            .map(|r| (r.item.clone(), r.preparation))
            .collect()
    };
    let want = |raw: bool| vec![("alpha.check".to_string(), false), ("alpha.raw".to_string(), raw)];
    assert_eq!(marks(&w), want(false), "no owner act opened the slice");
    let mut hire = OwnerAct::default();
    hire.act = ActKind::Hire;
    hire.specialist = Some("alpha".into());
    hire.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
    hire.provenance = Some(Provenance::Tty(TtyProvenance::default()));
    w.event(1, Event::OwnerAct(hire));
    let mut c = CharterOpened::default();
    c.id = PREP.into();
    c.specialist = "alpha".into();
    c.act = serde_json::to_value(w.now() + chrono::Duration::minutes(1))
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    w.event(1, Event::CharterOpened(c));
    assert_eq!(marks(&w), want(true));
}

/// A receipt of the slice at its lane head now, labelled `label`, as the engine records one: the ledger line, and
/// the done proof step record `step` that holds its digest ([`caster_state::proof::Receipts::index`]).
fn receipt_now(w: &World, step: &str, label: caster_contracts::proof::ReceiptLabel, minutes: i64) -> String {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem};
    let mut receipt = Receipt::default();
    receipt.id = ID.into();
    receipt.step = step.into();
    receipt.lane_head = w.repo.lane_head(ID).unwrap().to_string();
    receipt.integration = w.repo.git(&["rev-parse", "main"]);
    receipt.label = label;
    let mut run = ReceiptItem::default();
    run.item = "alpha.check".into();
    run.result = if label == caster_contracts::proof::ReceiptLabel::Failed {
        ItemResult::Timeout
    } else {
        ItemResult::Pass
    };
    receipt.items.push(run);
    let mut pair = StepProof::default();
    pair.lane_head = receipt.lane_head.clone();
    pair.integration = receipt.integration.clone();
    pair.receipt = caster_state::proof::receipt_digest(&receipt);
    let mut rec = StepRecord::default();
    rec.step = step.into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    let path = caster_state::engine::step_path(&w.ops, step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    w.event(minutes, Event::ProofRan(receipt.clone()));
    receipt.lane_head
}

/// A new lane commit of the slice, with its gate pass: a fix round's commit.
fn fixed(w: World, n: u32) -> World {
    let text = format!("one line\nfix {n}\n");
    let w = World {
        repo: w.repo.lane(ID, &[("src/g1-s1.txt", text.as_str())]),
        ops: w.ops,
    };
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    w
}

/// Specialists §5.4: after two proof-and-fix rounds with a failing item (failed receipts at two lane heads since the
/// slice last passed) the slice is `blocked`: no review, decision or merge of it ranks, its proof still does, the
/// owner gets an action, and the engine's card is raised once under the slice's specialist. A re-run on the same lane
/// head is no new round, a `claimed` receipt neither counts nor lifts it, and a passing one lifts it.
#[test]
fn second_failed_proof_round_flags_slice_blocked() {
    use caster_contracts::proof::ReceiptLabel;
    use caster_contracts::state::ActionKind;
    let team = "[specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
                [specialists.alpha]\nslices = [\"G*\"]\ncharter = \"G0\"\nowns = [\"docs/**\"]\n";
    let repo = FixtureRepo::new("main")
        .config(&config(team).replacen("schema = 1", "schema = 2", 1))
        .plan("G1", &[ID])
        .brief(ID)
        .lane(ID, &lane_files());
    let w = World::new(repo);
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    // The exam lints clean against the test's own team, with the `[proof]` section it needs (SP14.c).
    let cfg = config(&format!(
        "{PROOF_PATHS}

{team}"
    ))
    .replacen("schema = 1", "schema = 2", 1);
    owner_commits_exam(&w, &cfg, &exam("src/**"));
    assert_eq!(ranked(&w), [ActionKind::Proof]);
    // Round one fails, and its re-run on the same lane head fails again: one round, the review runs.
    let first = receipt_now(&w, "20260101-0001-proof-G1-S1", ReceiptLabel::Failed, 1);
    receipt_now(&w, "20260101-0002-proof-G1-S1", ReceiptLabel::Failed, 2);
    assert!(!w.flags(ID).contains(&Flag::Blocked));
    assert_eq!(ranked(&w), [ActionKind::Review]);
    // A fix whose proof is only claimed proves nothing: neither a round nor a pass.
    let w = fixed(w, 1);
    assert_eq!(ranked(&w), [ActionKind::Proof], "a fix commit is proved again");
    receipt_now(&w, "20260101-0003-proof-G1-S1", ReceiptLabel::Claimed, 3);
    assert!(!w.flags(ID).contains(&Flag::Blocked));
    // The next fix fails: the second round, so the slice is blocked.
    let w = fixed(w, 2);
    let second = receipt_now(&w, "20260101-0004-proof-G1-S1", ReceiptLabel::Failed, 4);
    assert!(w.flags(ID).contains(&Flag::Blocked), "{:?}", w.flags(ID));
    let actions = caster_state::next(&w.ctx(), 50).unwrap();
    let mine: Vec<_> = actions.iter().filter(|a| a.id.as_deref() == Some(ID)).collect();
    assert_eq!(
        mine.iter().map(|a| a.kind).collect::<Vec<_>>(),
        [ActionKind::AskOwner],
        "no review, decision or merge, so no fix: {actions:#?}"
    );
    let why = &mine[0].why;
    assert!(
        why.contains(&format!(
            "blocked: its proof failed at {}, {}",
            &first[..7],
            &second[..7]
        )),
        "{why}"
    );
    assert!(why.contains("alpha.check: timeout"), "{why}");
    // The tick view names the block, its card not raised yet; the card is raised once, under the specialist.
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert_eq!(view.blocked.len(), 1, "{:?}", view.blocked);
    assert_eq!(view.blocked[0].heads, [first.clone(), second.clone()]);
    assert!(!view.blocked[0].carded);
    let card = caster_state::proof::raise_card(&w.ctx(), &view.blocked[0]).unwrap();
    assert_eq!(card.group, "alpha");
    let added: Vec<_> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::AskAdded(a) => Some((a, l.src.engine)),
            _ => None,
        })
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].0.blocks, [ID]);
    assert_eq!(added[0].0.title, caster_state::proof::blocked_title(&view.blocked[0]));
    assert_eq!(added[0].1, Some(true), "the engine's card");
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.blocked[0].carded, "one card per block");
    // The owner's own fix is still proved (the block and its open card stay the owner's); a passing receipt lifts the
    // block.
    let w = fixed(w, 3);
    assert_eq!(
        ranked(&w),
        [ActionKind::Proof, ActionKind::AskOwner, ActionKind::AskOwner]
    );
    receipt_now(&w, "20260101-0005-proof-G1-S1", ReceiptLabel::Passed, 5);
    assert!(!w.flags(ID).contains(&Flag::Blocked));
    assert_eq!(
        ranked(&w),
        [ActionKind::Review, ActionKind::AskOwner],
        "the review runs again; the card stays open until the owner answers it"
    );
    assert!(caster_state::tick_view(&w.ctx()).unwrap().blocked.is_empty());
}

/// Specialists §5.4: a review must carry the proof's findings. One taken before its lane head's newest receipt failed
/// (here a re-run once the review passed) holds no finding of the proof's, so the slice is `stale_review` and is
/// reviewed again, which `review record` gives the findings; a review that carries them is decided as usual.
#[test]
fn failed_receipt_after_the_review_asks_for_a_new_review() {
    use caster_contracts::proof::ReceiptLabel;
    use caster_contracts::state::ActionKind;
    let w = reviewed();
    with_exam(&w, "src/**");
    assert_eq!(ranked(&w), [ActionKind::Proof], "no merge before the receipt");
    let head = receipt_now(&w, "20260101-0001-proof-G1-S1", ReceiptLabel::Passed, 1);
    assert_eq!(ranked(&w), [ActionKind::Merge]);
    // A failed line lane code appends, with no done proof step behind it, counts for nothing, here as for `review
    // record`, which reads the receipts through the same index (`Receipts::read`).
    let mut forged = caster_contracts::proof::Receipt::default();
    forged.id = ID.into();
    forged.step = "20260101-0009-proof-G1-S1".into();
    forged.lane_head = head.clone();
    forged.integration = w.repo.git(&["rev-parse", "main"]);
    forged.label = ReceiptLabel::Failed;
    w.event(2, Event::ProofRan(forged));
    assert_eq!(ranked(&w), [ActionKind::Merge]);
    let counted = caster_state::proof::Receipts::read(&w.ops).unwrap();
    assert_eq!(
        counted.of(ID).iter().map(|r| r.label).collect::<Vec<_>>(),
        [ReceiptLabel::Passed]
    );
    receipt_now(&w, "20260101-0002-proof-G1-S1", ReceiptLabel::Failed, 3);
    assert!(w.flags(ID).contains(&Flag::StaleReview), "{:?}", w.flags(ID));
    // A newer `claimed` receipt of the same head proves nothing, so it does not hide the failure.
    receipt_now(&w, "20260101-0003-proof-G1-S1", ReceiptLabel::Claimed, 4);
    assert!(w.flags(ID).contains(&Flag::StaleReview), "{:?}", w.flags(ID));
    let actions = caster_state::next(&w.ctx(), 50).unwrap();
    let review = actions.iter().find(|a| a.id.as_deref() == Some(ID)).unwrap();
    assert_eq!(review.kind, ActionKind::Review);
    assert_eq!(
        review.why,
        format!("the proof failed at {} after the review at {}", &head[..7], &head[..7])
    );
    // The new review carries the proof's finding: it is the review of the lane head, decided as usual.
    let path = w.ops.join("reviews").join("g1-s1.json");
    let mut r: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    r["findings"] = serde_json::json!([{"n": 1, "severity": "MUST", "lens": "proof", "file": "",
        "summary": "proof item alpha.check timed out", "source": "proof", "decision": null}]);
    std::fs::write(&path, r.to_string()).unwrap();
    assert!(!w.flags(ID).contains(&Flag::StaleReview), "{:?}", w.flags(ID));
    assert_eq!(ranked(&w), [ActionKind::Decide]);
}

#[test]
fn slice_without_items_needs_no_proof() {
    use caster_contracts::state::ActionKind;
    // No exam at all: 0.2's flow, a review straight away.
    let w = built();
    assert_eq!(ranked(&w), [ActionKind::Review]);
    assert!(caster_state::tick_view(&w.ctx()).unwrap().proof.due.is_empty());
    // An exam whose item the diff does not touch selects nothing: no proof step, no receipt needed.
    with_exam(&w, "docs/**");
    assert_eq!(ranked(&w), [ActionKind::Review]);
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert!(view.proof.due.is_empty(), "{:#?}", view.proof);
    assert_eq!(view.proof.exams.len(), 1, "the exam is read at the integration head");
}

/// What the engine's proof step leaves for a passing receipt of [`ID`] at `lane` on `integration`: its done step
/// record holding the pair and the line's digest, and the `proof.ran` line.
fn proved(w: &World, step: &str, lane: &str, integration: &str) {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
    let mut receipt = Receipt::default();
    receipt.id = ID.into();
    receipt.step = step.into();
    receipt.lane_head = lane.into();
    receipt.integration = integration.into();
    let mut run = ReceiptItem::default();
    run.item = "alpha.check".into();
    run.value = Some(0.5);
    run.result = ItemResult::Pass;
    receipt.items.push(run);
    receipt.label = ReceiptLabel::Passed;
    let mut pair = StepProof::default();
    pair.lane_head = lane.into();
    pair.integration = integration.into();
    pair.receipt = caster_state::proof::receipt_digest(&receipt);
    let mut rec = StepRecord::default();
    rec.step = step.into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    let path = caster_state::engine::step_path(&w.ops, step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    w.event(1, Event::ProofRan(receipt));
}

/// An owner's commit on the integration branch writing `path`; the new integration head.
fn move_integration(w: &World, path: &str) -> String {
    w.repo.write(
        path, "moved
",
    );
    w.repo.git(&["add", "--", path]);
    w.repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-02: move

Caster-Stage: owner",
    ]);
    w.repo.head()
}

/// SP14.a (`PROOF_STALE`, R-SPEC-03): a receipt of an older integration head still stands while the integration
/// branch's change since touches nothing its runs depend on, so the merge stays ranked; once a change touches an
/// `affected_by` of its item, only the proof runs again (no review, no merge, no lane action), and the engine's
/// receipt for the new head with the same lane head and review ranks the merge again.
#[test]
fn stale_receipt_reruns_proof_only() {
    use caster_contracts::state::ActionKind;
    let w = reviewed();
    with_exam(&w, "src/**");
    let lane = w.repo.lane_head(ID).unwrap().to_string();
    assert_eq!(ranked(&w), [ActionKind::Proof]);
    proved(&w, "20260101-0001-proof-G1-S1", &lane, &w.repo.head());
    assert_eq!(ranked(&w), [ActionKind::Merge]);

    move_integration(&w, "notes/elsewhere.md");
    assert_eq!(
        ranked(&w),
        [ActionKind::Merge],
        "an untouched affected_by keeps the receipt"
    );

    let head = move_integration(&w, "src/other.txt");
    assert_eq!(ranked(&w), [ActionKind::Proof], "only a proof job runs again");
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert_eq!(
        view.proof.due.get(ID).map(|d| d.lane_head.as_str()),
        Some(lane.as_str())
    );

    proved(&w, "20260101-0002-proof-G1-S1", &lane, &head);
    assert_eq!(w.repo.lane_head(ID), Some(lane.as_str()), "no lane commit");
    assert_eq!(ranked(&w), [ActionKind::Merge], "the same review merges");
}

/// SP14.c (`EXAM_INVALID` at the integration head): an exam an owner's commit left there that does not parse, or that
/// no longer lints against caster.toml there, holds the work it guards: no proof, review or merge of the slice ranks,
/// and `next` raises one owner card naming the exam, its problems and the slice, whose `do` is a `merge plan` read.
/// Once the owner fixes it, the proof is due again.
#[test]
fn invalid_head_exam_holds_work_with_one_owner_card() {
    use caster_contracts::state::{ActionKind, NextAction};
    let w = reviewed();
    let cards_of = |w: &World| -> Vec<NextAction> {
        caster_state::next(&w.ctx(), 50)
            .unwrap()
            .into_iter()
            .filter(|a| a.kind == ActionKind::AskOwner && a.why.contains("EXAM_INVALID"))
            .collect()
    };
    // It does not parse: alpha's owns (the default affected_by) cover the slice's work.
    owner_commits_exam(&w, &team_config(PROOF_PATHS), "items = [\n");
    assert_eq!(ranked(&w), [], "no proof, review or merge while the exam holds it");
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert_eq!(view.proof.held.get(ID), Some(&vec!["alpha".to_string()]));
    assert!(view.proof.due.is_empty(), "{:#?}", view.proof);
    let cards = cards_of(&w);
    assert_eq!(cards.len(), 1, "{cards:#?}");
    for want in ["specialists/alpha/proof/exam.toml", "does not parse", ID, "owner fixes"] {
        assert!(cards[0].why.contains(want), "{want}: {}", cards[0].why);
    }
    assert_eq!(cards[0].id, None);
    assert_eq!(cards[0].do_.cmd.as_deref(), Some("caster merge plan G1-S1"));
    assert!(caster_state::card(&w.ctx()).unwrap().owner.needs_owner);

    // It parses, and an owner change of caster.toml makes it invalid: its instrument is outside the instrument paths.
    owner_commits_exam(&w, &team_config(""), &exam("src/**"));
    assert_eq!(ranked(&w), []);
    let cards = cards_of(&w);
    assert!(cards.len() == 1 && cards[0].why.contains("EX006"), "{cards:#?}");

    // The owner's fix: the proof of the slice is due again, and the card is gone.
    owner_commits_exam(&w, &team_config(PROOF_PATHS), &exam("src/**"));
    assert_eq!(ranked(&w), [ActionKind::Proof]);
    assert!(cards_of(&w).is_empty());
}

// Machine leases (specialists §8): `@machine/display` and `@machine/quiet` in `touches` serialize the work that takes
// them; besides building lanes, a fix step under way holds its slice's.

/// The plan file of two slices, `G1-S1` touching `first` and `G1-S2` touching `second`, as `slice new` writes it.
fn lease_plan(first: &[&str], second: &[&str]) -> String {
    let list = |t: &[&str]| t.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(", ");
    format!(
        "[[slice]]\nid = \"G1-S1\"\ntitle = \"Fixture slice G1-S1\"\ntouches = [{}]\n\n\
         [[slice]]\nid = \"G1-S2\"\ntitle = \"Fixture slice G1-S2\"\ntouches = [{}]\n",
        list(first),
        list(second)
    )
}

/// An engine step record of `G1-S1` of `kind` in `state`, written where the engine writes it.
fn step_of(
    w: &World,
    step: &str,
    kind: caster_contracts::engine::StepKind,
    state: caster_contracts::engine::StepState,
) {
    let mut rec = caster_contracts::engine::StepRecord::default();
    rec.step = step.into();
    rec.kind = kind;
    rec.slice = Some(ID.into());
    rec.state = state;
    let path = caster_state::engine::step_path(&w.ops, step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
}

#[test]
fn fix_step_touching_a_lease_counts_as_busy() {
    use caster_contracts::engine::{StepKind, StepState};
    use caster_contracts::state::ActionKind;
    const S2: &str = "G1-S2";
    // G1-S1 is reviewed (no longer building), G1-S2 briefed: their paths do not overlap, both take the display.
    let w = World::new(repo().plan("G1", &[ID, S2]).brief(ID).brief(S2).lane(ID, &lane_files()));
    let head = w.repo.lane_head(ID).unwrap().to_string();
    w.gate_pass(&head);
    w.review(ID, &head, 0);
    w.plan_file(&lease_plan(
        &["src/g1-s1.txt", caster_state::MACHINE_DISPLAY],
        &[caster_state::MACHINE_DISPLAY],
    ));
    let launches = |w: &World| -> Vec<String> {
        caster_state::next(&w.ctx(), 50)
            .unwrap()
            .into_iter()
            .filter(|a| a.kind == ActionKind::Launch)
            .filter_map(|a| a.id)
            .collect()
    };
    assert_eq!(w.stage(ID), Stage::Reviewed);
    assert_eq!(launches(&w), [S2], "a reviewed slice holds no lease by itself");

    // A fix step of G1-S1 under way holds the display: G1-S2 does not launch, and the tick view names the holder.
    for state in [StepState::Running, StepState::WaitingOwner, StepState::Limited] {
        step_of(&w, "20260101-0001-fix-G1-S1", StepKind::Fix, state);
        assert!(launches(&w).is_empty(), "{state:?}");
    }
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    assert_eq!(
        view.leases.held.get(caster_state::MACHINE_DISPLAY),
        Some(&vec![caster_state::LeaseHolder::new(ID, caster_state::HolderKind::Fix)]),
        "{:#?}",
        view.leases
    );
    assert!(!view.leases.held.contains_key(caster_state::MACHINE_QUIET));

    // Ended, it holds nothing; and a fix of a slice whose touches name no lease never held one.
    step_of(&w, "20260101-0001-fix-G1-S1", StepKind::Fix, StepState::Done);
    assert_eq!(launches(&w), [S2]);
    w.plan_file(&lease_plan(&["src/g1-s1.txt"], &[caster_state::MACHINE_DISPLAY]));
    step_of(&w, "20260101-0002-fix-G1-S1", StepKind::Fix, StepState::Running);
    assert_eq!(
        launches(&w),
        [S2],
        "a fix holds only the leases its slice's touches name"
    );

    // Another lease is not held: G1-S2 on the quiet machine launches beside the display fix.
    w.plan_file(&lease_plan(
        &["src/g1-s1.txt", caster_state::MACHINE_DISPLAY],
        &[caster_state::MACHINE_QUIET],
    ));
    assert_eq!(launches(&w), [S2]);
}

/// Specialists §8 (SP18.f): `status --full` lists each proof due that has not started with what it waits for, and the
/// jobs the engine queued for the machine as `next`'s owner card names them, for the app: each job's slice, the
/// specialists whose runs take the lease and when it was queued, the minutes and the night window. A proof the engine
/// has not queued yet waits for the machine but is on no card; once the owner's act lets it go, it waits for nothing.
#[test]
fn full_status_lists_due_proofs_and_the_machine_card() {
    use caster_contracts::engine::{EngineState, MachineWait, StepKind, StepState};
    use caster_contracts::state::{ActionKind, DueProof};
    let w = built();
    // A night window two to three hours after the test clock, in local time: by day for the whole test.
    let local = |m: i64| (w.now() + chrono::Duration::minutes(m)).with_timezone(&chrono::Local);
    let window = format!("{}-{}", local(120).format("%H:%M"), local(180).format("%H:%M"));
    let leased = exam("src/**").replacen(
        "affected_by = [\"src/**\"]\n",
        "affected_by = [\"src/**\"]\nlease = \"display\"\n",
        1,
    );
    owner_commits_exam(
        &w,
        &team_config(&format!("{PROOF_PATHS}\nnight = \"{window}\"")),
        &leased,
    );
    // Computed afresh each time: the snapshot cache's key does not follow `state.json` or the step records.
    let full = |w: &World| {
        let _ = std::fs::remove_file(w.ops.join("snapshot.json"));
        caster_state::snapshot(&w.ctx(), caster_state::Detail::Full).unwrap()
    };
    let due = |machine: bool| {
        let mut d = DueProof::default();
        d.slice = Some(ID.into());
        d.machine = machine;
        d
    };

    // Due, not queued yet: it waits for the machine, and no card offers an act that would not let it go.
    let snap = full(&w);
    assert_eq!(snap.proofs, [due(true)]);
    assert_eq!(snap.machine, None);

    // Queued by the engine five minutes before the clock: the card lists it.
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    let mut queued = MachineWait::default();
    queued.slice = ID.into();
    queued.lane_head = w.repo.lane_head(ID).unwrap().to_string();
    queued.integration = view.proof.integration.clone();
    queued.since = Some(w.now() - chrono::Duration::minutes(5));
    let mut state = EngineState::default();
    state.machine = vec![queued];
    let path = caster_state::engine::state_path(&w.ops);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
    let snap = full(&w);
    assert_eq!(snap.proofs, [due(true)]);
    let card = snap.machine.clone().expect("the machine card");
    let jobs: Vec<(&str, Vec<String>, chrono::DateTime<chrono::Utc>)> = card
        .jobs
        .iter()
        .map(|j| (j.slice.as_str(), j.specialists.clone(), j.since))
        .collect();
    assert_eq!(
        jobs,
        [(ID, vec!["alpha".to_string()], w.now() - chrono::Duration::minutes(5))]
    );
    assert_eq!(
        (card.minutes, card.display, card.night.as_deref()),
        (30, true, Some(window.as_str()))
    );
    // `next`'s owner card reads the same jobs.
    let actions = caster_state::next(&w.ctx(), 50).unwrap();
    let ask = actions
        .iter()
        .find(|a| a.kind == ActionKind::AskOwner && a.do_.cmd.as_deref() == Some("caster machine"))
        .expect("the owner card");
    assert!(
        ask.why.starts_with("alpha needs the screen for ~30 min."),
        "{}",
        ask.why
    );

    // Under way, it is an engine step: neither due here nor on the card.
    let mut rec = caster_contracts::engine::StepRecord::default();
    rec.step = "20260101-0001-proof-G1-S1".into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Running;
    let step = caster_state::engine::step_path(&w.ops, &rec.step);
    std::fs::create_dir_all(step.parent().unwrap()).unwrap();
    std::fs::write(&step, serde_json::to_string(&rec).unwrap()).unwrap();
    let snap = full(&w);
    assert!(snap.proofs.is_empty(), "{:#?}", snap.proofs);
    assert_eq!(snap.machine, None);
    std::fs::remove_file(&step).unwrap();

    // The owner's act lets it go: due, it waits for nothing, and the card is gone.
    w.owner_act(0, World::act(ActKind::Machine));
    let snap = full(&w);
    assert_eq!(snap.proofs, [due(false)]);
    assert_eq!(snap.machine, None);
}

#[test]
fn slice_new_refuses_unknown_machine_token() {
    let w = World::new(repo());
    let mut r = caster_op::Registry::new();
    caster_state::register(&mut r);
    // Any other `@` word is refused, with the two leases named, and nothing is written.
    let rel = w.repo.project_config().paths.plan.clone();
    for bad in ["@machine/gpu", "@machine/display/x", "@display", "@"] {
        let e = r
            .run_json(
                &w.ctx(),
                "slice.new",
                serde_json::json!({"id": "G1-S1", "title": "One", "touches": ["src/**", bad]}),
            )
            .unwrap_err();
        assert_eq!(e.code.as_str(), "USAGE", "{bad}: {}", e.message);
        assert!(
            e.message.contains(bad)
                && e.message.contains(caster_state::MACHINE_DISPLAY)
                && e.message.contains(caster_state::MACHINE_QUIET),
            "{}",
            e.message
        );
        assert!(!w.root().join(&rel).exists(), "{bad}: nothing is written");
    }
    // The two leases are accepted and recorded as given.
    r.run_json(
        &w.ctx(),
        "slice.new",
        serde_json::json!({"id": "G1-S1", "title": "One",
            "touches": ["src/**", caster_state::MACHINE_DISPLAY, caster_state::MACHINE_QUIET]}),
    )
    .unwrap();
    let plan = caster_formats::plan::parse(&std::fs::read_to_string(w.root().join(&rel)).unwrap()).unwrap();
    assert_eq!(
        plan.slice[0].touches,
        ["src/**", caster_state::MACHINE_DISPLAY, caster_state::MACHINE_QUIET]
    );
}

/// A running proof job holds the leases of the items it runs: the due selection at the pair its record measures, and,
/// once the integration head moved, every lease the exams name at the head it measures as well as at the new one, so
/// an exam change that drops a lease does not free the display under a job that still uses it. By day the due job
/// waits for the owner's `machine` act; once under way it waits for nothing.
#[test]
fn running_proof_job_holds_the_leases_of_the_head_it_measures() {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    let w = built();
    let leased = exam("src/**").replace("args = ", "lease = \"display\"\nargs = ");
    owner_commits_exam(&w, &team_config(PROOF_PATHS), &leased);
    let view = caster_state::tick_view(&w.ctx()).unwrap();
    let due = view.proof.due.get(ID).expect("the proof is due").clone();
    assert_eq!(
        view.leases
            .proofs
            .get(ID)
            .map(|t| t.iter().cloned().collect::<Vec<_>>()),
        Some(vec![caster_state::MACHINE_DISPLAY.to_string()])
    );
    // By day, with no `machine` act, the due display proof waits for the owner (specialists §8).
    assert!(view.leases.machine.contains_key(ID), "{:#?}", view.leases);
    let mut pair = StepProof::default();
    pair.lane_head = due.lane_head.clone();
    pair.integration = view.proof.integration.clone();
    let mut rec = StepRecord::default();
    rec.step = "20260101-0001-proof-G1-S1".into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Running;
    rec.proof = Some(pair);
    let path = caster_state::engine::step_path(&w.ops, &rec.step);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    let holders = |w: &World| {
        caster_state::tick_view(&w.ctx())
            .unwrap()
            .leases
            .held
            .get(caster_state::MACHINE_DISPLAY)
            .cloned()
            .unwrap_or_default()
    };
    let job = vec![caster_state::LeaseHolder::new(ID, caster_state::HolderKind::Proof)];
    assert_eq!(holders(&w), job, "the due selection's lease");
    // Under way (started at night, or let go), it waits for nothing even by day.
    assert!(caster_state::tick_view(&w.ctx()).unwrap().leases.machine.is_empty());

    // The owner drops the lease at the integration head while the job runs: the job still holds the display.
    owner_commits_exam(&w, &team_config(PROOF_PATHS), &exam("src/**"));
    assert!(caster_state::tick_view(&w.ctx()).unwrap().leases.proofs.is_empty());
    assert_eq!(holders(&w), job, "the lease named at the head the job measures");

    // Ended, it holds nothing.
    rec.state = StepState::Done;
    std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
    assert!(holders(&w).is_empty());
}

/// Specialists §6.5 (SP19.a, SP19.b): a reviewed slice whose plan entry rebaselines items merges only with the owner's
/// accept of their candidates, read as the merge reads it. While an item ran in no proof job there is nothing to
/// accept: an owner card, no merge. Once the receipt that stands ran them all, its merge is offered once (the merge
/// records the `REBASELINE_PENDING` refusal the accept binds to); with that refusal open at the lane head, an owner
/// card whose command is the accept with the lane head's sha8; after the accept, the merge, under another `why`. A
/// proof job that runs again for the same lane head needs a new refusal and a new accept. `owner state` lists the
/// rebaseline while (and only while) that card stands, with the refused commit and the receipt it answers (SP19.f).
#[test]
fn rebaselining_slice_waits_for_the_owner_not_for_a_merge() {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::input::OwnerStateInput;
    use caster_contracts::ledger::MergeRefused;
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
    use caster_contracts::state::{ActionKind, NextAction, RebaselineRequest};
    use caster_op::Op;
    let w = reviewed();
    assert_eq!(ranked(&w), [ActionKind::Merge]);
    let path = w.root().join(w.repo.project_config().paths.plan.clone());
    let text = std::fs::read_to_string(&path).unwrap();
    let entry = format!("id = \"{ID}\"\n");
    assert!(text.contains(&entry), "{text}");
    let with = text.replacen(
        &entry,
        &format!("{entry}rebaseline = [\"alpha.check\", \"alpha.look\"]\n"),
        1,
    );
    std::fs::write(&path, with).unwrap();
    let lane = w.repo.lane_head(ID).unwrap().to_string();
    let actions = || -> Vec<NextAction> {
        caster_state::next(&w.ctx(), 50)
            .unwrap()
            .into_iter()
            .filter(|a| a.id.as_deref() == Some(ID))
            .collect()
    };
    let one = |kind: ActionKind| -> NextAction {
        let a = actions();
        assert_eq!(a.len(), 1, "{a:#?}");
        assert_eq!(a[0].kind, kind, "{a:#?}");
        a[0].clone()
    };
    let waiting = || -> Vec<RebaselineRequest> {
        caster_state::OwnerStateOp::run(&w.ctx(), OwnerStateInput::default())
            .expect("owner state")
            .0
            .rebaseline
    };
    // No receipt ran them: nothing to accept.
    let a = one(ActionKind::AskOwner);
    assert!(
        a.why
            .starts_with("rebaselines alpha.check, alpha.look, which ran in no proof job"),
        "{}",
        a.why
    );
    // A receipt whose runs of both items ran (in report mode, failing or not), as the engine's proof step records one.
    let receipt = |step: &str, minutes: i64| {
        let mut r = Receipt::default();
        r.id = ID.into();
        r.step = step.into();
        r.lane_head = lane.clone();
        r.integration = w.repo.git(&["rev-parse", "main"]);
        r.label = ReceiptLabel::Claimed;
        for (item, result) in [("alpha.check", ItemResult::Pass), ("alpha.look", ItemResult::Fail)] {
            let mut run = ReceiptItem::default();
            run.item = item.into();
            run.result = result;
            run.report = true;
            r.items.push(run);
        }
        let mut pair = StepProof::default();
        pair.lane_head = r.lane_head.clone();
        pair.integration = r.integration.clone();
        pair.receipt = caster_state::proof::receipt_digest(&r);
        let mut rec = StepRecord::default();
        rec.step = step.into();
        rec.kind = StepKind::Proof;
        rec.slice = Some(ID.into());
        rec.state = StepState::Done;
        rec.proof = Some(pair);
        let path = caster_state::engine::step_path(&w.ops, step);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&rec).unwrap()).unwrap();
        w.event(minutes, Event::ProofRan(r));
    };
    assert!(waiting().is_empty(), "nothing ran: nothing to accept");
    receipt("20260101-001-proof", 1);
    assert!(waiting().is_empty(), "not refused yet");
    let a = one(ActionKind::Merge);
    assert!(
        a.why
            .ends_with("rebaselines alpha.check, alpha.look: the merge records the commit the owner's accept binds to"),
        "{}",
        a.why
    );
    // The merge refused it at the lane head: the owner's card, with the accept to run.
    let mut refused = MergeRefused::default();
    refused.id = ID.into();
    refused.code = "REBASELINE_PENDING".into();
    refused.sha = lane.clone();
    w.event(2, Event::MergeRefused(refused));
    let a = one(ActionKind::AskOwner);
    assert!(
        a.why.starts_with(&format!(
            "rebaselines alpha.check, alpha.look: the candidate goldens its proof kept at {} wait for your accept",
            &lane[..8]
        )),
        "{}",
        a.why
    );
    assert_eq!(
        a.do_.cmd.as_deref(),
        Some(format!("caster baseline accept {ID} {}", &lane[..8]).as_str())
    );
    // `owner state` lists it as the card stands: the refused commit in full and the receipt whose candidates it binds.
    let listed = waiting();
    assert_eq!(listed.len(), 1, "{listed:#?}");
    assert_eq!(listed[0].id, ID);
    assert_eq!(listed[0].items, ["alpha.check", "alpha.look"]);
    assert_eq!(listed[0].sha, lane);
    assert_eq!(listed[0].step, "20260101-001-proof");
    assert_eq!(listed[0].at, w.now() + chrono::Duration::minutes(2));
    // The owner's accept of the refused commit: the merge, with its own `why`.
    let mut accept = World::act(ActKind::Accept);
    accept.id = Some(ID.into());
    accept.sha = Some(lane.clone());
    w.owner_act(3, accept.clone());
    assert!(waiting().is_empty(), "accepted");
    let a = one(ActionKind::Merge);
    assert!(
        a.why
            .ends_with(&format!("; the owner accepted its rebaseline at {}", &lane[..8])),
        "{}",
        a.why
    );
    // A proof job ran again for the lane head: its candidates are new, so the merge is offered once again to record
    // their refusal, and an accept of the older refusal given meanwhile changes nothing.
    receipt("20260101-002-proof", 4);
    let unrefused = |a: NextAction| {
        assert_eq!(a.kind, ActionKind::Merge);
        assert!(
            a.why
                .ends_with("the merge records the commit the owner's accept binds to"),
            "{}",
            a.why
        );
    };
    unrefused(one(ActionKind::Merge));
    assert!(waiting().is_empty(), "the older refusal answers an older receipt");
    w.owner_act(5, accept.clone());
    unrefused(one(ActionKind::Merge));
    // Refused for the new receipt: the card, until a new accept.
    let mut again = MergeRefused::default();
    again.id = ID.into();
    again.code = "REBASELINE_PENDING".into();
    again.sha = lane.clone();
    w.event(6, Event::MergeRefused(again));
    assert_eq!(one(ActionKind::AskOwner).do_.cmd, a_cmd(&lane));
    let listed = waiting();
    assert_eq!(listed.len(), 1, "{listed:#?}");
    assert_eq!(listed[0].step, "20260101-002-proof", "the new candidates");
    w.owner_act(7, accept);
    assert!(waiting().is_empty());
    assert_eq!(ranked(&w), [ActionKind::Merge]);
    let a = one(ActionKind::Merge);
    assert!(
        a.why
            .ends_with(&format!("; the owner accepted its rebaseline at {}", &lane[..8])),
        "{}",
        a.why
    );
}

/// The accept command of the owner's rebaseline card for [`ID`] at `lane`.
fn a_cmd(lane: &str) -> Option<String> {
    Some(format!("caster baseline accept {ID} {}", &lane[..8]))
}
