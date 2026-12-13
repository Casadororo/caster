//! The brief ops beyond the main flow (architecture §6.6, §8.2): the secret lint on every brief write, lint of all
//! briefs, the placeholder check of a fresh skeleton, `brief show` of a section and from a
//! transcript, the refusals of `brief new` and `brief commit`, and the exam items a brief's `proof:` lines name
//! (BR010, BR011: docs/design/specialists.md §7.3).

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::{BriefMode, GateResult};
use caster_contracts::input::{BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput, GateInstallInput};
use caster_flow::{BriefCommitOp, BriefLintOp, BriefNewOp, BriefShowOp, GateInstallOp, PLACEHOLDER_RULE, SECRET_RULE};
use caster_op::{Op, RenderOpts, RenderText, fakes};
use caster_testkit::{FixtureRepo, brief_text};
use common::{ID, World, code, config, config_full, err, make_executable};

fn lint(w: &World, id: Option<&str>, all: bool) -> caster_contracts::flow::BriefLint {
    let mut i = BriefLintInput::default();
    i.id = id.map(str::to_string);
    i.all = all;
    BriefLintOp::run(&w.ctx(), i).expect("brief lint").0
}

fn commit(w: &World, ids: &[&str]) -> Result<caster_contracts::flow::BriefCommitOutput, caster_contracts::CasterError> {
    let mut i = BriefCommitInput::default();
    i.ids = ids.iter().map(|s| (*s).to_string()).collect();
    i.summary = "brief".into();
    BriefCommitOp::run(&w.ctx(), i).map(|o| o.0)
}

fn new(
    w: &World,
    id: &str,
    mode: BriefMode,
) -> Result<caster_contracts::flow::BriefNewOutput, caster_contracts::CasterError> {
    let mut i = BriefNewInput::default();
    i.id = id.into();
    i.mode = mode;
    BriefNewOp::run(&w.ctx(), i).map(|o| o.0)
}

#[test]
fn brief_ops_lint_secrets_and_placeholders() {
    let cfg = config_full("\"echo verify\"", "", "", "");
    let w = World::with_config(&cfg);

    // A fresh skeleton keeps its placeholders, which the lint reports, so it cannot be committed as is.
    let s = new(&w, ID, BriefMode::Spike).expect("brief new");
    let text = std::fs::read_to_string(w.root().join(&s.path)).unwrap();
    assert!(text.contains("mode=SPIKE"), "{text}");
    let l = lint(&w, Some(ID), false);
    assert!(!l.ok);
    assert!(
        l.briefs[0].findings.iter().any(|f| f.rule == PLACEHOLDER_RULE),
        "{:?}",
        l.briefs[0].findings
    );
    assert_eq!(
        code(new(&w, ID, BriefMode::Full)),
        ErrorCode::DirtyTree,
        "an existing brief stays"
    );
    // A brief that holds a secret: lint reports the class, commit refuses it, and no message echoes the value.
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    w.repo.write(
        &s.path,
        &brief_text(ID).replace("Everything else.", &format!("Everything else. token = {token}")),
    );
    let l = lint(&w, Some(ID), false);
    let secret: Vec<_> = l.briefs[0].findings.iter().filter(|f| f.rule == SECRET_RULE).collect();
    assert!(!secret.is_empty(), "{:?}", l.briefs[0].findings);
    assert!(secret.iter().all(|f| !f.message.contains(&token)));
    let e = err(commit(&w, &[ID]));
    assert_eq!(e.code, ErrorCode::SecretDetected);
    assert!(!e.message.contains(&token), "{}", e.message);

    // --all lints every brief file but the template; the text form names each finding.
    w.repo.write(&s.path, &brief_text(ID));
    w.repo.write("docs/process/briefs/G1-S2.md", "no title\n");
    w.repo.write("docs/process/briefs/_TEMPLATE.md", "# <ID>: <title>\n");
    let all = lint(&w, None, true);
    assert_eq!(
        all.briefs.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        vec![ID, "G1-S2"]
    );
    assert!(all.briefs[0].findings.is_empty(), "{:?}", all.briefs[0].findings);
    assert!(!all.ok);
    let mut text = String::new();
    caster_flow::Out(all).render_text(&mut text, &RenderOpts::default());
    assert!(
        text.contains("G1-S1 ok") && text.contains("1 of 2 brief(s) have findings"),
        "{text}"
    );

    // brief commit holds briefs only: another staged change refuses it.
    std::fs::remove_file(w.root().join("docs/process/briefs/G1-S2.md")).unwrap();
    w.repo.write("other.txt", "x\n");
    w.repo.git(&["add", "other.txt"]);
    assert_eq!(code(commit(&w, &[ID])), ErrorCode::DirtyTree);
    w.repo.git(&["rm", "-q", "--cached", "other.txt"]);
    commit(&w, &[ID]).expect("brief commit");

    // On another branch, the integration worktree cannot take a brief commit.
    w.repo.git(&["switch", "-q", "-c", "side"]);
    w.repo.write(&s.path, &format!("{}\nmore\n", brief_text(ID)));
    assert_eq!(code(commit(&w, &[ID])), ErrorCode::GitFailed);
}

/// The tree of a commit in the world's main checkout.
fn tree_of(w: &World, rev: &str) -> String {
    w.repo
        .git(&["rev-parse", &format!("{rev}^{{tree}}")])
        .trim()
        .to_string()
}

/// A brief commit through caster's gate hook leaves a pass for its exact tree, or nothing (a run of 2026-12-05 had
/// one brief committed while another slice's working copy sat untracked in the integration worktree: the hook's gate
/// passed but recorded nothing, and the push refused `GATE_MISSING`). Another file in the worktree refuses it before
/// it runs (`DIRTY_TREE`), the brief left unstaged; a hook that records no pass gets its commit put back
/// (`GATE_MISSING`), HEAD and the brief's index entry as before.
#[test]
fn brief_commit_through_the_gate_records_a_pass_for_its_tree_or_does_not_stay() {
    let w = World::with_config(&config());
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["add", "--all"]);
    w.repo.git(&["commit", "-q", "--no-verify", "-m", "hooks"]);
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let rel = "docs/process/briefs/G1-S1.md";
    let other = "docs/process/briefs/G1-S2.md";
    w.repo.write(rel, &brief_text(ID));
    w.repo.write(other, &brief_text("G1-S2"));

    let before = w.repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let e = err(commit(&w, &[ID]));
    assert_eq!(e.code, ErrorCode::DirtyTree, "{}", e.message);
    assert!(e.message.contains(other), "{}", e.message);
    assert_eq!(w.repo.git(&["rev-parse", "HEAD"]).trim(), before, "nothing committed");
    assert!(
        w.repo.git(&["ls-files", "--", rel]).trim().is_empty(),
        "the brief is not left staged"
    );

    // Alone in the worktree, it commits through the hook, which records the pass for the commit's tree.
    std::fs::remove_file(w.root().join(other)).unwrap();
    let done = commit(&w, &[ID]).expect("brief commit");
    let tree = tree_of(&w, &done.sha);
    assert!(
        w.gate_records()
            .iter()
            .any(|r| r.tree == tree && r.result == GateResult::Pass),
        "{:?}",
        w.gate_log()
    );

    // A hook that says it is caster's but records nothing: the commit is put back.
    w.repo.write(
        ".caster/hooks/pre-commit",
        "#!/bin/sh\n# records no pass\ncaster_verify_sha8='0123abcd'\nexit 0\n",
    );
    make_executable(&w.root().join(".caster/hooks/pre-commit"));
    w.repo
        .git(&["commit", "-q", "--no-verify", "-am", "a hook that records nothing"]);
    let head = w.repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let staged = w.repo.git(&["ls-files", "-s", "--", rel]);
    w.repo.write(rel, &format!("{}\nmore\n", brief_text(ID)));
    let e = err(commit(&w, &[ID]));
    assert_eq!(e.code, ErrorCode::GateMissing, "{}", e.message);
    assert!(e.message.contains("put back"), "{}", e.message);
    assert_eq!(
        w.repo.git(&["rev-parse", "HEAD"]).trim(),
        head,
        "the commit did not stay"
    );
    assert_eq!(
        w.repo.git(&["ls-files", "-s", "--", rel]),
        staged,
        "its index entry as before"
    );
    assert!(
        std::fs::read_to_string(w.root().join(rel)).unwrap().ends_with("more\n"),
        "the working copy stays"
    );
}

#[test]
fn brief_show_sections_and_transcript() {
    let w = World::new(FixtureRepo::new("main").config(&config()).brief(ID));
    let mut i = BriefShowInput::default();
    i.id = ID.into();
    i.section = Some("stop rule".into());
    let shown = BriefShowOp::run(&w.ctx(), i).expect("brief show").0;
    assert!(shown.text.starts_with("## Stop rule\n"), "{}", shown.text);
    let mut i = BriefShowInput::default();
    i.id = ID.into();
    i.section = Some("Nonexistent".into());
    assert_eq!(code(BriefShowOp::run(&w.ctx(), i).map(|o| o.0)), ErrorCode::NotFound);
    let mut i = BriefShowInput::default();
    i.id = "G7-S7".into();
    assert_eq!(code(BriefShowOp::run(&w.ctx(), i).map(|o| o.0)), ErrorCode::NotFound);

    // --from-transcript: the newest copy of the brief in a transcript, out of its code fence.
    let old = brief_text(ID).replace("One hour.", "Two hours.");
    let new = brief_text(ID);
    let transcript = w.repo.scratch().join("t.jsonl");
    let mut ctx = w.ctx();
    ctx.providers.transcripts = std::sync::Arc::new(fakes::FakeTranscripts::default().with_texts(
        transcript.clone(),
        vec![
            format!("Draft:\n```markdown\n{old}```\n"),
            "unrelated text that is long enough to be read".to_string(),
            format!("Final:\n\n```markdown\n{new}```\nDone."),
        ],
    ));
    let mut i = BriefShowInput::default();
    i.id = ID.into();
    i.from_transcript = Some(transcript.clone());
    let shown = BriefShowOp::run(&ctx, i).expect("brief show --from-transcript").0;
    assert_eq!(shown.text, new);
    assert_eq!(shown.commit, None);
    let mut i = BriefShowInput::default();
    i.id = "G1-S2".into();
    i.from_transcript = Some(transcript);
    assert_eq!(code(BriefShowOp::run(&ctx, i).map(|o| o.0)), ErrorCode::NotFound);
}

/// A project with the Head and one specialist, `alpha`, on the `DOC` tracks (docs/design/specialists.md §3.1).
fn team_config() -> String {
    "schema = 2\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n\n\
     [gate]\nverify = \"echo verify\"\n\n\
     [proof]\ninstrument_paths = [\"tools/proof/**\"]\n\n\
     [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
     [specialists.alpha]\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/guide/**\"]\n"
        .to_string()
}

/// `alpha`'s exam: the class `guide` requires a capture that takes a scene and a style judge, neither armed (no
/// threshold, no arguments); `extra` is in no class and armed.
const ALPHA_EXAM: &str = "[items.\"alpha.capture\"]\nkind = \"producer\"\ntier = \"baseline\"\n\
    instrument = \"tools/proof/capture.py\"\nargs = \"--scene {scene} --out {out}\"\n\
    scenes = [\"wide\", \"close\"]\n\n\
    [items.\"alpha.style\"]\nkind = \"judge\"\ntier = \"metric\"\ninstrument = \"tools/proof/style.py\"\n\n\
    [items.\"alpha.extra\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/extra.py\"\n\
    args = \"--out {out}\"\nthreshold = { problems = { value = 0, direction = \"lower_is_tighter\" } }\n\n\
    [classes.guide]\nrequired = [\"alpha.capture\", \"alpha.style\"]\n";

/// The plan entries of the BR010 tests: `(id, class)`, an empty class for none.
const PLANNED: [(&str, &str); 4] = [
    ("DOC1-S1", "guide"),
    ("DOC1-S2", "guide"),
    ("DOC1-S3", ""),
    ("DOC1-S4", "absent"),
];

/// A repository of [`team_config`] whose integration head holds `exam` as `alpha`'s exam and a plan
/// with [`PLANNED`].
fn team_world(exam: &str) -> World {
    let repo = FixtureRepo::new("main").config(&team_config());
    let mut plan = String::new();
    for (id, class) in PLANNED {
        plan.push_str(&format!("[[slice]]\nid = \"{id}\"\ntitle = \"Write part {id}\"\n"));
        if !class.is_empty() {
            plan.push_str(&format!("class = \"{class}\"\n"));
        }
        plan.push('\n');
    }
    repo.write("docs/process/plan.toml", &plan);
    repo.write(EXAM_PATH, exam);
    repo.git(&["add", "-A"]);
    World::new(repo.commit("Owner 2026-01-01: the exam and the plan", &[("Caster-Stage", "owner")]))
}

/// `alpha`'s exam in [`team_config`]'s project.
const EXAM_PATH: &str = "specialists/alpha/proof/exam.toml";

/// The fixture brief of `id` with `lines` added to its acceptance block, written as its working copy.
fn write_brief(w: &World, id: &str, lines: &[&str]) {
    let mut extra = String::new();
    for l in lines {
        extra.push_str(l);
        extra.push('\n');
    }
    let text = brief_text(id).replace("```\n## Out of scope", &format!("{extra}```\n## Out of scope"));
    assert!(lines.is_empty() || text.contains(lines[0]), "{text}");
    w.repo.write(&format!("docs/process/briefs/{id}.md"), &text);
}

/// The rules of one brief's lint findings.
fn rules_of(w: &World, id: &str) -> Vec<String> {
    lint(w, Some(id), false).briefs[0]
        .findings
        .iter()
        .map(|f| f.rule.clone())
        .collect()
}

/// BR010 (specialists §7.3): a brief whose slice's plan entry has a class names, in a `proof:` line, every item that
/// class requires in its specialist's exam at the integration head, not the working copy's; BR011 reads the items
/// of the same exam; `brief new` writes those lines into the skeleton, and `brief commit` refuses a brief that misses
/// one.
#[test]
fn brief_lint_br010_refuses_missing_required_item() {
    let w = team_world(ALPHA_EXAM);
    // The working copy's exam requires nothing: the lint reads the head's.
    w.repo.write(
        EXAM_PATH,
        &ALPHA_EXAM.replace("required = [\"alpha.capture\", \"alpha.style\"]", "required = []"),
    );

    write_brief(&w, "DOC1-S1", &[]);
    let l = lint(&w, Some("DOC1-S1"), false);
    let found = &l.briefs[0].findings;
    assert_eq!(
        found.iter().map(|f| f.rule.as_str()).collect::<Vec<_>>(),
        ["BR010", "BR010"],
        "{found:?}"
    );
    assert!(found[0].message.contains("`proof: alpha.capture`"), "{found:?}");
    assert!(found[1].message.contains("`proof: alpha.style`"), "{found:?}");
    assert_eq!(code(commit(&w, &["DOC1-S1"])), ErrorCode::BriefLint);

    write_brief(&w, "DOC1-S1", &["proof: alpha.style"]);
    assert_eq!(rules_of(&w, "DOC1-S1"), ["BR010"]);

    // Every required item named, one with a scene of the head's exam, and an item outside the class: clean.
    write_brief(
        &w,
        "DOC1-S1",
        &[
            "proof: alpha.capture scene=close",
            "proof: alpha.style",
            "proof: alpha.extra",
        ],
    );
    assert_eq!(rules_of(&w, "DOC1-S1"), Vec::<String>::new());
    commit(&w, &["DOC1-S1"]).expect("a brief that names its class's items commits");

    // BR011 against the head's items: a scene the item lacks, a key it has no placeholder for, an item no exam has.
    for (line, why) in [
        ("proof: alpha.capture scene=far", "not one of its scenes"),
        ("proof: alpha.capture out=elsewhere", "has no {out}"),
        ("proof: alpha.nothing", "no usable exam at the integration head defines"),
        ("proof: beta.capture", "no usable exam at the integration head defines"),
    ] {
        write_brief(&w, "DOC1-S2", &["proof: alpha.capture", "proof: alpha.style", line]);
        let l = lint(&w, Some("DOC1-S2"), false);
        let found = &l.briefs[0].findings;
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].rule, "BR011", "{line}");
        assert!(found[0].message.contains(why), "{line}: {found:?}");
    }

    // A slice of no class may name only an armed item: `alpha.capture` has no threshold and `alpha.style` no
    // arguments at the head, so their runs could only fail; the armed `alpha.extra` is clean.
    for (line, why) in [
        ("proof: alpha.capture", "has not armed yet (it has no threshold)"),
        ("proof: alpha.style", "has not armed yet (it has no arguments)"),
    ] {
        write_brief(&w, "DOC1-S3", &[line]);
        let l = lint(&w, Some("DOC1-S3"), false);
        let found = &l.briefs[0].findings;
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].rule, "BR011", "{line}");
        assert!(found[0].message.contains(why), "{line}: {found:?}");
    }
    write_brief(&w, "DOC1-S3", &["proof: alpha.extra"]);
    assert_eq!(rules_of(&w, "DOC1-S3"), Vec::<String>::new());
    std::fs::remove_file(w.root().join("docs/process/briefs/DOC1-S3.md")).unwrap();

    // `brief new` writes the class's `proof:` lines into the skeleton, so only its placeholders remain.
    std::fs::remove_file(w.root().join("docs/process/briefs/DOC1-S2.md")).unwrap();
    let s = new(&w, "DOC1-S2", BriefMode::Full).expect("brief new");
    let text = std::fs::read_to_string(w.root().join(&s.path)).unwrap();
    assert!(
        text.contains(
            "bar: <a numeric claim the reviewer checks, for example p95_ms <= 50>\n\
             proof: alpha.capture\nproof: alpha.style\n```\n"
        ),
        "{text}"
    );
    assert_eq!(
        rules_of(&w, "DOC1-S2").iter().filter(|r| r.starts_with("BR01")).count(),
        0,
        "{text}"
    );
    // A slice with no class gets no `proof:` line.
    let s = new(&w, "DOC1-S3", BriefMode::Spike).expect("brief new");
    let text = std::fs::read_to_string(w.root().join(&s.path)).unwrap();
    assert!(!text.contains("proof:"), "{text}");
}

/// BR010 needs a class and a usable exam: a slice with no class, a class the exam lacks, a slice the plan does not
/// list, and an exam at the head that does not parse ask for no `proof:` line (the merge refuses an exam that cannot
/// be used); a `proof:` line still names an item only an exam at the head can define.
#[test]
fn brief_lint_br010_skips_a_slice_without_class() {
    let w = team_world(ALPHA_EXAM);
    for id in ["DOC1-S3", "DOC1-S4", "DOC2-S1"] {
        write_brief(&w, id, &[]);
        assert_eq!(rules_of(&w, id), Vec::<String>::new(), "{id}");
    }
    // The same slice with a class asks for its items.
    write_brief(&w, "DOC1-S1", &[]);
    assert_eq!(rules_of(&w, "DOC1-S1"), ["BR010", "BR010"]);

    // An exam at the head that does not parse (an unknown key): no BR010, and no item for a `proof:` line.
    let broken = team_world(&ALPHA_EXAM.replace("[classes.guide]\n", "[classes.guide]\nweight = 2\n"));
    write_brief(&broken, "DOC1-S1", &[]);
    assert_eq!(rules_of(&broken, "DOC1-S1"), Vec::<String>::new());
    write_brief(&broken, "DOC1-S1", &["proof: alpha.capture"]);
    let l = lint(&broken, Some("DOC1-S1"), false);
    let found = &l.briefs[0].findings;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule, "BR011");
    assert!(found[0].message.contains("no usable exam"), "{found:?}");
    // ... and `brief new` writes no `proof:` line for its class.
    let s = new(&broken, "DOC1-S2", BriefMode::Full).expect("brief new");
    let text = std::fs::read_to_string(broken.root().join(&s.path)).unwrap();
    assert!(!text.contains("proof:"), "{text}");

    // A project with no specialist: a brief without `proof:` lines lints as before, and one with a line names
    // nothing.
    let plain = World::with_config(&config());
    write_brief(&plain, ID, &[]);
    assert_eq!(rules_of(&plain, ID), Vec::<String>::new());
    write_brief(&plain, ID, &["proof: alpha.capture"]);
    assert_eq!(rules_of(&plain, ID), ["BR011"]);
}

/// BR009 as the merge reads it: a `run:` line the merger's policy refuses before anything runs is refused at lint,
/// with the check the acceptance runs. Acceptance pass 11's line: a `python -I -c "..."` one-liner whose
/// double-quoted program holds a backtick, which starts a command substitution in sh, so the policy cannot parse
/// it. A plain `python -m unittest` line and a one-liner without one pass.
#[test]
fn brief_lint_br009_refuses_a_run_line_the_merge_policy_cannot_parse() {
    let w = World::with_config(&config());
    let unittest = "run: python -m unittest discover -s tests -t . -q";
    let one_liner = "run: python -I -c \"import glob,sys; sys.exit(0 if glob.glob('tests/*.py') else 1)\"";
    write_brief(&w, ID, &[unittest, one_liner]);
    assert_eq!(rules_of(&w, ID), Vec::<String>::new());

    let tick = '`';
    let unparsable = format!(
        "run: python -I -c \"import re,sys; q='Is it?'; sys.exit(1 if re.search(r'[;!\\\"\\x27{tick}]|: ',q) else 0)\""
    );
    write_brief(&w, ID, &[unittest, &unparsable]);
    let l = lint(&w, Some(ID), false);
    assert!(!l.ok);
    let findings = &l.briefs[0].findings;
    assert_eq!(findings.len(), 1, "{findings:?}");
    let f = &findings[0];
    assert_eq!(f.rule, "BR009");
    assert!(
        f.message.contains("PARSE") && f.message.contains("script"),
        "{}",
        f.message
    );
    let text = std::fs::read_to_string(w.root().join(format!("docs/process/briefs/{ID}.md"))).unwrap();
    let at = text
        .lines()
        .position(|l| l == unparsable)
        .map(|i| u32::try_from(i + 1).unwrap());
    assert_eq!(f.line, at, "the finding names the line");
}
