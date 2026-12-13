//! `caster specialist hire` (SP9.c, SP9.d, docs/design/specialists.md §6.1): the owner act that writes a draft's
//! config block and directory into an adopted fixture project, commits them through the gate, and asks the charter
//! path to record the act and open the preparation slices; and everything it refuses without writing. The charter
//! path here is caster-op's fake, which records what it is asked: what the real one (caster-state's) writes is
//! tested where both crates meet, in `crates/caster/tests/hire.rs`.

mod common;

use caster_adopt::{AdoptCommitOp, SpecialistHireOp, load_hire_draft};
use caster_contracts::adopt::SpecialistHireOutput;
use caster_contracts::config::{ProducedPath, SpecialistClass, SpecialistSection};
use caster_contracts::input::{AdoptCommitInput, PresetArg, SpecialistHireInput};
use caster_contracts::ledger::ActKind;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::fakes::{CharterCall, FakeCharter};
use caster_op::{Capabilities, Ctx, Op};
use caster_templates::specialist_template;
use common::{World, plan_lines, snapshot_files};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The Head, as an adopted project's `caster.toml` holds it.
const HEAD: &str = "\n[specialists.head]\nname = \"Head\"\nscope = \"Everything no other specialist owns.\"\n\
                    slices = [\"F*\", \"H*\"]\ncharter = \"HQ0\"\nowns = [\"src/core/**\"]\n";

/// An adopted project (generic preset, its passing bootstrap gate) whose committed `caster.toml` declares the Head.
fn team() -> World {
    let w = World::new();
    w.init(PresetArg::Generic);
    AdoptCommitOp::run(&w.ctx(), AdoptCommitInput::default()).expect("adopt commit");
    let text = w.read("caster.toml").expect("caster.toml");
    assert!(text.contains("schema = 1"), "{text}");
    w.write(
        "caster.toml",
        &format!("{}{HEAD}", text.replacen("schema = 1", "schema = 2", 1)),
    );
    w.git(&["add", "--", "caster.toml"]).expect("add");
    w.git(&["commit", "--no-verify", "-q", "-m", "the Head"])
        .expect("commit");
    w
}

fn alpha() -> SpecialistSection {
    let mut s = SpecialistSection::default();
    s.name = "Alpha".into();
    s.scope = "One area of the project.".into();
    s.charter = "ALP0".into();
    s.owns = vec!["src/alpha/**".into()];
    let mut c = SpecialistClass::default();
    c.sample = 0.5;
    c.paths = vec!["src/alpha/core/**".into()];
    s.classes.insert("core".into(), c);
    s
}

/// Writes the draft of `section` from the template `kind` in `build/hire/<id>/`, with `extra` after the block.
fn draft_with(w: &World, id: &str, kind: &str, section: &SpecialistSection, extra: &str) {
    let block = specialist_template(kind, id, section).expect("template").config_block;
    w.write(&format!("build/hire/{id}/specialist.toml"), &format!("{block}{extra}"));
    w.write(
        &format!("build/hire/{id}/hire.toml"),
        &format!("template = \"{kind}\"\n"),
    );
}

fn draft(w: &World, section: &SpecialistSection) {
    draft_with(w, "alpha", "basic", section, "");
}

/// The fixture's context with the owner capability, as the owner's terminal has it.
fn owner_ctx(w: &World) -> Ctx {
    let mut ctx = w.ctx();
    ctx.caps = Capabilities::all();
    ctx
}

fn hire(ctx: &Ctx, id: &str, from: Option<&str>) -> Result<SpecialistHireOutput, CasterError> {
    let mut input = SpecialistHireInput::default();
    input.id = id.to_string();
    input.from = from.map(str::to_string);
    SpecialistHireOp::run(ctx, input).map(|o| o.0)
}

/// The calls the world's charter path got outside `--plan`: the hires that recorded their act and opened slices.
fn recorded_opens(w: &World) -> Vec<CharterCall> {
    w.charter.calls().into_iter().filter(|c| !c.plan).collect()
}

/// The (specialist, title, after) of each slice a call asked for.
fn asked(call: &CharterCall) -> Vec<(String, String, Vec<usize>)> {
    call.slices
        .iter()
        .map(|s| (s.specialist.clone(), s.title.clone(), s.after.clone()))
        .collect()
}

/// The repository as it stands, the drafts aside: HEAD, every file with its bytes, and `git status`.
fn state(w: &World) -> (String, BTreeMap<String, Vec<u8>>, String) {
    let files = snapshot_files(w.root())
        .into_iter()
        .filter(|(p, _)| !p.starts_with("build/"))
        .collect();
    (
        w.git(&["rev-parse", "HEAD"]).expect("HEAD"),
        files,
        w.git(&["status", "--porcelain"]).expect("status"),
    )
}

#[test]
fn hire_writes_block_and_skeleton_commits_and_records_the_act() {
    let w = team();
    draft(&w, &alpha());
    let charter = "# Charter: the draft's own\n\n## Never\n\n- Nothing yet.\n\n## No-penalty exit\n\nStop and ask.\n";
    w.write("build/hire/alpha/canon/charter.md", charter);
    let head = w.git(&["rev-parse", "HEAD"]).expect("HEAD");
    let before = state(&w);

    // The plan: caster.toml's diff and each new file; nothing is written.
    let mut plan_ctx = owner_ctx(&w);
    plan_ctx.opts.plan = true;
    let plan = hire(&plan_ctx, "alpha", Some("build/hire/alpha")).expect("plan");
    assert!(plan.result.is_none() && !plan.recorded && plan.sha.is_empty() && plan.act.is_none());
    assert_eq!(
        plan_lines(&plan.plan),
        [
            "replace caster.toml",
            "create specialists/alpha/canon/charter.md",
            "create specialists/alpha/canon/standards.md",
            "create specialists/alpha/proof/exam.toml",
            "create specialists/alpha/proof/rubric.toml",
        ]
    );
    let diff = &plan.plan.steps[0].diff;
    assert!(
        diff.contains("+[specialists.alpha]") && diff.contains("+name = \"Alpha\""),
        "{diff}"
    );
    assert!(!diff.contains("-schema"), "the schema is 2 already: {diff}");
    assert_eq!(
        plan.from_template,
        ["canon/standards.md", "proof/exam.toml", "proof/rubric.toml"]
    );
    assert_eq!(
        (plan.draft.as_str(), plan.template.as_str()),
        ("build/hire/alpha", "basic")
    );
    assert_eq!(plan.branch, "main");
    assert!(plan.subject.ends_with(": hire alpha"), "{}", plan.subject);
    assert_eq!(state(&w), before);
    // The slices it would open, from the charter path asked without writing.
    assert_eq!(plan.slices.len(), 5, "{:?}", plan.slices);
    assert!(!plan.plan_subject.is_empty());
    // Without --yes and without a terminal, the plan only.
    let mut no = owner_ctx(&w);
    no.opts.yes = false;
    assert!(hire(&no, "alpha", None).expect("plan").result.is_none());
    assert_eq!(state(&w), before);
    assert!(recorded_opens(&w).is_empty());
    assert!(w.charter.calls().iter().all(|c| c.plan && c.act.sha.is_none()));

    let out = hire(&owner_ctx(&w), "alpha", None).expect("hires");
    assert!(out.recorded && out.result.is_some());
    assert_eq!(out.sha, w.git(&["rev-parse", "HEAD"]).expect("HEAD"));
    assert_eq!(w.git(&["rev-parse", "HEAD~1"]).expect("parent"), head, "one commit");
    let committed: Vec<String> = w
        .git(&["show", "--name-only", "--format=", "HEAD"])
        .expect("show")
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        committed,
        [
            "caster.toml",
            "specialists/alpha/canon/charter.md",
            "specialists/alpha/canon/standards.md",
            "specialists/alpha/proof/exam.toml",
            "specialists/alpha/proof/rubric.toml",
        ]
    );
    let message = w.git(&["log", "-1", "--format=%B"]).expect("log");
    assert_eq!(message.lines().next(), Some(out.subject.as_str()));
    assert!(message.contains("Caster-Stage: owner"), "{message}");
    assert_eq!(
        w.git(&["status", "--porcelain"]).expect("status"),
        "",
        "the draft is ignored"
    );

    // caster.toml loads with the block as the draft wrote it, and the files are the draft's, else the template's.
    let cfg = caster_core::config::Project::load(&w.root().join("caster.toml"))
        .expect("loads")
        .cfg;
    let drafted = load_hire_draft(&w.root().join("build/hire/alpha"), "alpha").expect("draft");
    assert_eq!(cfg.specialists["alpha"], drafted.section);
    assert_eq!(cfg.specialists.len(), 2);
    assert_eq!(w.read("specialists/alpha/canon/charter.md").as_deref(), Some(charter));
    assert!(
        w.read("specialists/alpha/canon/standards.md")
            .expect("standards")
            .starts_with("# Standards: Alpha")
    );

    // After the commit, once: the charter path records the hire act of that commit and opens the slices it was
    // asked for without writing before anything was written.
    let real = recorded_opens(&w);
    assert_eq!(real.len(), 1, "{real:?}");
    let call = &real[0];
    assert_eq!((call.op.as_str(), call.commit), ("specialist.hire", true));
    assert_eq!(call.act.act, ActKind::Hire);
    assert_eq!(call.act.specialist.as_deref(), Some("alpha"));
    assert_eq!(call.act.sha.as_deref(), Some(out.sha.as_str()));
    assert_eq!(out.act.as_ref(), Some(&call.act));
    assert!(
        w.charter
            .calls()
            .iter()
            .filter(|c| c.plan)
            .all(|c| c.slices == call.slices),
        "the rehearsal asked for the same slices"
    );
    // The Head lacks the basic template's instrument: its slice first; then the preparation, each slice after the one
    // before, the exam also after the instrument.
    let prep = specialist_template("basic", "alpha", &alpha())
        .expect("template")
        .preparation;
    let title = |i: usize| prep.slice[i].title.clone();
    let alpha_slice = |i: usize, after: Vec<usize>| ("alpha".to_string(), title(i), after);
    assert_eq!(
        asked(call),
        [
            (
                "head".to_string(),
                "Instrument run-checks: tools/proof/run-checks.py".to_string(),
                vec![]
            ),
            alpha_slice(0, vec![]),
            alpha_slice(1, vec![1]),
            alpha_slice(2, vec![2, 0]),
            alpha_slice(3, vec![3]),
        ]
    );
    assert!(call.slices.iter().all(|s| s.depends.is_empty()));
    // Each slice's goal, for its brief: the Head's the need's purpose, each preparation slice its own.
    let goals: Vec<&str> = call.slices.iter().map(|s| s.goal.as_str()).collect();
    let mut want = vec![prep.need[0].purpose.trim()];
    want.extend(prep.slice.iter().map(|s| s.goal.trim()));
    assert_eq!(goals, want);
    assert!(goals.iter().all(|g| !g.is_empty()));
    assert_eq!(
        out.slices[1].goal,
        prep.slice[0].goal.trim(),
        "the output's slices carry them"
    );
    assert_eq!(
        out.slices.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["head#1", "alpha#2", "alpha#3", "alpha#4", "alpha#5"]
    );
    assert_eq!(out.slices[3].depends, ["alpha#3", "head#1"]);
}

#[test]
fn hire_resumes_when_the_act_was_not_recorded() {
    let w = team();
    draft(&w, &alpha());
    let head = w.git(&["rev-parse", "HEAD"]).expect("HEAD");
    // The charter path fails after the commit (the ops-dir lock held, say): the block and the directory are
    // committed with no act and no slice, and the error says to run the hire again.
    let mut failing = owner_ctx(&w);
    let broken = Arc::new(FakeCharter::failing(CasterError::new(
        ErrorCode::LockTimeout,
        "the ops dir is locked",
    )));
    failing.providers.charter = broken.clone();
    let e = hire(&failing, "alpha", None).expect_err("the charter path fails");
    assert_eq!(e.code, ErrorCode::LockTimeout, "{e:?}");
    assert!(
        e.message.contains("is hired in commit") && e.message.contains("run `caster specialist hire alpha` again"),
        "{}",
        e.message
    );
    let hired = w.git(&["rev-parse", "HEAD"]).expect("HEAD");
    assert_eq!(w.git(&["rev-parse", "HEAD~1"]).expect("parent"), head);
    assert_eq!(broken.calls().iter().filter(|c| c.plan).count(), 1, "rehearsed first");

    // Run again: nothing new is written or committed; the act of that commit is recorded and the slices opened.
    let before = state(&w);
    let mut plan_ctx = owner_ctx(&w);
    plan_ctx.opts.plan = true;
    let plan = hire(&plan_ctx, "alpha", None).expect("plan of the resume");
    assert!(plan.resumed && !plan.recorded && plan.slices.len() == 5);
    assert!(recorded_opens(&w).is_empty());
    let out = hire(&owner_ctx(&w), "alpha", None).expect("resumes");
    assert!(out.resumed && out.recorded && out.result.is_none());
    assert_eq!(out.sha, hired);
    assert!(out.subject.ends_with(": hire alpha"), "{}", out.subject);
    assert_eq!(state(&w), before, "nothing written or committed");
    let real = recorded_opens(&w);
    assert_eq!(real.len(), 1);
    assert_eq!(real[0].act.sha.as_deref(), Some(hired.as_str()));
    assert_eq!(real[0].slices, broken.calls()[0].slices);

    // A draft whose files are not the commit's names no hire commit: a specialist the project has already.
    w.write("build/hire/alpha/canon/charter.md", "# Charter: another\n");
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("not the commit's files");
    assert_eq!(e.code, ErrorCode::TxnConflict, "{e:?}");
    assert!(e.message.contains("no commit"), "{}", e.message);
    std::fs::remove_file(w.root().join("build/hire/alpha/canon/charter.md")).expect("rm");
    // A later commit that added a file under the directory is not the hire's: the act still names the hire commit.
    w.write("specialists/alpha/research/notes.md", "the owner's\n");
    w.git(&["add", "--", "specialists/alpha/research/notes.md"])
        .expect("add");
    w.git(&["commit", "--no-verify", "-q", "-m", "notes"]).expect("commit");
    let again = hire(&owner_ctx(&w), "alpha", None).expect("resumes again: the fake records nothing");
    assert_eq!(again.sha, hired);

    // A draft that is not the committed block is a specialist the project has already.
    let mut other = alpha();
    other.scope = "Another area.".into();
    draft(&w, &other);
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("not the draft");
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(e.message.contains("already a specialist"), "{}", e.message);
    assert_eq!(recorded_opens(&w).len(), 2);
}

#[test]
fn hire_opens_no_head_slice_for_an_instrument_planned_or_present() {
    // The Head's slice for the instrument is planned already (by an earlier hire): the exam waits for it.
    let w = team();
    w.write(
        "docs/process/plan.toml",
        "[[slice]]\nid = \"HQ0-S1\"\ntitle = \"Instrument run-checks: tools/proof/run-checks.py\"\n",
    );
    w.git(&["add", "--", "docs/process/plan.toml"]).expect("add");
    w.git(&["commit", "--no-verify", "-q", "-m", "plan"]).expect("commit");
    draft(&w, &alpha());
    hire(&owner_ctx(&w), "alpha", None).expect("hires");
    let real = recorded_opens(&w);
    assert_eq!(real.len(), 1);
    assert!(real[0].slices.iter().all(|s| s.specialist == "alpha"), "{real:?}");
    assert_eq!(real[0].slices[2].depends, ["HQ0-S1"]);
    assert_eq!(real[0].slices[2].after, [1]);

    // The instrument is in the integration worktree: nothing waits for it. (Committed: an untracked file there would
    // refuse the hire's commit, whose gate could record no pass for its tree.)
    let w = team();
    w.write("tools/proof/run-checks.py", "raise SystemExit(0)\n");
    w.git(&["add", "--", "tools/proof/run-checks.py"]).expect("add");
    w.git(&["commit", "--no-verify", "-q", "-m", "the instrument"])
        .expect("commit");
    draft(&w, &alpha());
    hire(&owner_ctx(&w), "alpha", None).expect("hires");
    let real = recorded_opens(&w);
    assert_eq!(real[0].slices.len(), 4);
    assert!(
        real[0]
            .slices
            .iter()
            .all(|s| s.specialist == "alpha" && s.depends.is_empty())
    );
}

#[test]
fn hire_refuses_a_secret_in_a_slice_title() {
    // A slice title goes into the plan: the secret lint reads it before anything is asked or written.
    let w = team();
    draft(&w, &alpha());
    let token = format!("ghp_{}", "A1b2C3d4E5F6".repeat(3));
    w.write(
        "build/hire/alpha/slices.toml",
        &format!("[[slice]]\nid = \"ALP0-S1\"\ntitle = \"see {token}\"\n"),
    );
    let before = state(&w);
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("a secret in a title");
    assert_eq!(e.code, ErrorCode::SecretDetected, "{e:?}");
    assert!(e.message.contains("slices.toml"), "{}", e.message);
    assert!(!e.message.contains(&token));
    assert!(w.charter.calls().is_empty());
    assert_eq!(state(&w), before);
    // A goal and a need's purpose go into the plan too, for the briefs.
    for prep in [
        format!(
            "[[slice]]\nid = \"ALP0-S1\"\ntitle = \"Research\"\ngoal = \"\"\"\nWrite the dossier.\nsee {token}\"\"\"\n"
        ),
        format!(
            "[[slice]]\nid = \"ALP0-S1\"\ntitle = \"Research\"\n\n[[need]]\nkind = \"instrument\"\nname = \"probe\"\n\
             path = \"tools/proof/probe\"\npurpose = \"Reads {token}.\"\n"
        ),
    ] {
        w.write("build/hire/alpha/slices.toml", &prep);
        let e = hire(&owner_ctx(&w), "alpha", None).expect_err("a secret in a goal or a purpose");
        assert_eq!(e.code, ErrorCode::SecretDetected, "{prep}: {e:?}");
        assert!(e.message.contains("slices.toml"), "{}", e.message);
        assert!(w.charter.calls().is_empty());
        assert_eq!(state(&w), before);
    }
}

#[test]
fn hire_raises_a_schema_1_file_to_schema_2() {
    // A project whose Head is not declared yet can hire it first: the file is still schema 1.
    let w = World::new();
    w.init(PresetArg::Generic);
    AdoptCommitOp::run(&w.ctx(), AdoptCommitInput::default()).expect("adopt commit");
    let mut head = SpecialistSection::default();
    head.name = "Lead".into();
    head.scope = "Everything no other specialist owns.".into();
    head.charter = "HQ0".into();
    head.owns = vec!["src/**".into()];
    draft_with(&w, "head", "basic", &head, "");
    let out = hire(&owner_ctx(&w), "head", None).expect("hires the Head");
    assert!(out.recorded);
    let diff = &out.plan.steps[0].diff;
    assert!(diff.contains("-schema = 1") && diff.contains("+schema = 2"), "{diff}");
    let cfg = caster_core::config::Project::load(&w.root().join("caster.toml"))
        .expect("loads")
        .cfg;
    assert_eq!(cfg.schema, 2);
    assert_eq!(cfg.specialists["head"].name, "Lead");
}

#[test]
fn hire_refuses_invalid_draft_without_writing() {
    let w = team();
    let before = state(&w);
    let mut overlap = alpha();
    overlap.owns = vec!["src/core/**".into()];
    overlap.classes.get_mut("core").expect("class").paths = vec!["src/core/x/**".into()];
    let mut uncovered = alpha();
    uncovered.slices = vec!["BET*".into()];
    let mut outside = alpha();
    outside.classes.get_mut("core").expect("class").paths = vec!["docs/elsewhere/**".into()];
    let mut named = alpha();
    named.name = "Head".into();
    let mut produces = alpha();
    let mut p = ProducedPath::default();
    p.path = "src/alpha/out/**".into();
    p.to = vec!["nobody".into()];
    produces.produces = vec![p];
    let cases: [(&str, SpecialistSection, &str); 6] = [
        ("CFG030", overlap, ""),
        ("CFG031", uncovered, ""),
        ("CFG032", alpha(), "\n[specialists.alpha.models]\npainter = \"opus\"\n"),
        ("CFG033", outside, ""),
        ("CFG034", named, ""),
        ("CFG035", produces, ""),
    ];
    for (code, section, extra) in cases {
        draft_with(&w, "alpha", "basic", &section, extra);
        let e = hire(&owner_ctx(&w), "alpha", None).expect_err(code);
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{code}: {e:?}");
        assert!(e.message.contains(code), "{code}: {}", e.message);
        assert_eq!(state(&w), before, "{code}: nothing written");
    }
    // A key serde would drop (a warning, CFG020) is refused too: the owner hires what the draft says.
    draft_with(
        &w,
        "alpha",
        "basic",
        &alpha(),
        "\n[specialists.alpha.classes.extra]\npaths = [\"src/alpha/x/**\"]\ntypo = 1\n",
    );
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("CFG020");
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
    assert!(e.message.contains("CFG020"), "{}", e.message);
    // Keys with no header are a valid draft alone, but appended they would land in caster.toml's last table.
    w.write(
        "build/hire/alpha/specialist.toml",
        "specialists.alpha.name = \"Alpha\"\nspecialists.alpha.scope = \"One area.\"\n\
         specialists.alpha.slices = [\"ALP*\"]\nspecialists.alpha.charter = \"ALP0\"\n\
         specialists.alpha.owns = [\"src/alpha/**\"]\n",
    );
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("keys with no header");
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
    assert_eq!(state(&w), before);
    assert!(recorded_opens(&w).is_empty());
}

#[test]
fn hire_rejects_display_name_equal_to_act_word() {
    let w = team();
    let before = state(&w);
    for name in ["Hire", "hold", "Charter", "abrir frente"] {
        let mut s = alpha();
        s.name = name.into();
        draft(&w, &s);
        let e = hire(&owner_ctx(&w), "alpha", None).expect_err(name);
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{name}: {e:?}");
        assert!(e.message.contains("CFG034"), "{name}: {}", e.message);
    }
    assert_eq!(state(&w), before);
    assert!(recorded_opens(&w).is_empty());
}

#[test]
fn hire_draft_outside_build_hire_refused() {
    let w = team();
    draft(&w, &alpha());
    // The same draft elsewhere, in the repository and outside it.
    for (rel, text) in [
        ("specialist.toml", w.read("build/hire/alpha/specialist.toml")),
        ("hire.toml", w.read("build/hire/alpha/hire.toml")),
    ] {
        let text = text.expect("draft file");
        w.write(&format!("drafts/alpha/{rel}"), &text);
        let outside = w.repo.scratch().join("elsewhere").join("alpha");
        std::fs::create_dir_all(&outside).expect("mkdir");
        std::fs::write(outside.join(rel), &text).expect("write");
    }
    let before = state(&w);
    let outside = w.repo.scratch().join("elsewhere").join("alpha");
    let outside = outside.to_string_lossy().into_owned();
    for from in [
        "drafts/alpha",
        "build/hire/alpha/../../../drafts/alpha",
        outside.as_str(),
        "build/hire",
        "build/hire/beta",
    ] {
        let e = hire(&owner_ctx(&w), "alpha", Some(from)).expect_err(from);
        assert_eq!(e.code, ErrorCode::Usage, "{from}: {e:?}");
    }
    // An ID outside the grammar is refused before it names a path.
    let long = "x".repeat(33);
    for id in ["../alpha", "Alpha", "alpha/x", "", long.as_str(), "a\\b"] {
        let e = hire(&owner_ctx(&w), id, None).expect_err(id);
        assert_eq!(e.code, ErrorCode::Usage, "{id:?}: {e:?}");
    }
    // No draft in build/hire.
    assert_eq!(
        hire(&owner_ctx(&w), "beta", None).expect_err("no draft").code,
        ErrorCode::NotFound
    );
    // A link in the draft's place: a symbolic link, or on Windows without the right to make one a junction, which
    // needs none.
    let link = w.root().join("build/hire/gamma");
    let target = w.root().join("drafts/alpha");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&target, &link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&target, &link).is_ok()
        || std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .output()
            .is_ok_and(|o| o.status.success());
    #[cfg(windows)]
    assert!(linked, "neither a symbolic link nor a junction could be made");
    if linked {
        w.write(
            "drafts/alpha/specialist.toml",
            &w.read("drafts/alpha/specialist.toml")
                .expect("block")
                .replace("specialists.alpha", "specialists.gamma"),
        );
        let e = hire(&owner_ctx(&w), "gamma", None).expect_err("a link");
        assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
        assert!(e.message.contains("link"), "{}", e.message);
    }
    assert_eq!(state(&w).0, before.0);
    assert!(!w.root().join("specialists").exists());
    assert!(recorded_opens(&w).is_empty());
}

#[test]
fn hire_refuses_a_dirty_integration_worktree() {
    let w = team();
    draft(&w, &alpha());
    let config = w.read("caster.toml").expect("caster.toml");

    // caster.toml changed and not committed.
    w.write("caster.toml", &format!("{config}\n# a note\n"));
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("caster.toml changed");
    assert_eq!(e.code, ErrorCode::DirtyTree, "{e:?}");
    w.write("caster.toml", &config);

    // Another change staged.
    w.write("notes.txt", "the owner's\n");
    w.git(&["add", "--", "notes.txt"]).expect("add");
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("staged");
    assert_eq!(e.code, ErrorCode::DirtyTree, "{e:?}");
    w.git(&["rm", "--cached", "-q", "--", "notes.txt"]).expect("unstage");

    // The specialist's directory exists already.
    w.write("specialists/alpha/canon/old.md", "kept\n");
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("directory exists");
    assert_eq!(e.code, ErrorCode::TxnConflict, "{e:?}");
    std::fs::remove_dir_all(w.root().join("specialists")).expect("rm");

    // Another branch checked out.
    w.git(&["switch", "-q", "-c", "side"]).expect("switch");
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("another branch");
    assert_eq!(e.code, ErrorCode::GitFailed, "{e:?}");
    w.git(&["switch", "-q", "main"]).expect("switch back");

    // No gate hook to commit through.
    let hook = w.root().join(".caster/hooks/pre-commit");
    let kept = std::fs::read(&hook).expect("the hook");
    std::fs::remove_file(&hook).expect("rm");
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("no gate hook");
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
    std::fs::write(&hook, kept).expect("put back");
    assert!(recorded_opens(&w).is_empty());
    assert_eq!(w.read("caster.toml").as_deref(), Some(config.as_str()));
}

#[test]
fn hire_refuses_a_secret_in_the_draft() {
    let w = team();
    draft(&w, &alpha());
    let before = state(&w);
    let token = format!("ghp_{}", "A1b2C3d4E5F6".repeat(3));
    w.write(
        "build/hire/alpha/research/dossier.md",
        &format!("# Dossier\n\nThe key: {token}\n"),
    );
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("a secret");
    assert_eq!(e.code, ErrorCode::SecretDetected, "{e:?}");
    assert!(e.message.contains("research/dossier.md"), "{}", e.message);
    assert!(!e.message.contains(&token));
    assert_eq!(state(&w), before);
    assert!(recorded_opens(&w).is_empty());
}

#[test]
fn hire_commit_refused_by_the_gate_puts_everything_back() {
    let w = team();
    draft(&w, &alpha());
    // A gate that refuses every commit.
    w.write(
        ".caster/hooks/pre-commit",
        "#!/bin/sh\necho 'the gate refuses' >&2\nexit 1\n",
    );
    let before = state(&w);
    let e = hire(&owner_ctx(&w), "alpha", None).expect_err("the gate refuses");
    assert_eq!(e.code, ErrorCode::GitFailed, "{e:?}");
    assert!(e.message.contains("nothing was hired"), "{}", e.message);
    assert_eq!(
        state(&w),
        before,
        "caster.toml, the index and the work tree are as they were"
    );
    assert!(!w.root().join("specialists").exists());
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]).expect("diff"), "");
    assert!(recorded_opens(&w).is_empty());
}
