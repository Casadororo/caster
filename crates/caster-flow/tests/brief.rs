//! The brief ops beyond the main flow (architecture §6.6, §8.2): the secret lint on every brief write, lint of all
//! briefs and as an executor brief, the placeholder check of a fresh skeleton, `brief show` of a section and from a
//! transcript, and the refusals of `brief new` and `brief commit`.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::BriefMode;
use caster_contracts::input::{BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput};
use caster_flow::{BriefCommitOp, BriefLintOp, BriefNewOp, BriefShowOp, PLACEHOLDER_RULE, SECRET_RULE};
use caster_op::{Op, RenderOpts, RenderText};
use caster_testkit::{FixtureRepo, brief_text};
use common::{ID, World, code, config, config_full, err};

fn lint(w: &World, id: Option<&str>, all: bool, executor: Option<&str>) -> caster_contracts::flow::BriefLint {
    let mut i = BriefLintInput::default();
    i.id = id.map(str::to_string);
    i.all = all;
    i.executor = executor.map(str::to_string);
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
    executor: Option<&str>,
) -> Result<caster_contracts::flow::BriefNewOutput, caster_contracts::CasterError> {
    let mut i = BriefNewInput::default();
    i.id = id.into();
    i.mode = mode;
    i.executor = executor.map(str::to_string);
    BriefNewOp::run(&w.ctx(), i).map(|o| o.0)
}

#[test]
fn brief_ops_lint_secrets_and_placeholders() {
    let cfg = config_full(
        "\"echo verify\"",
        "",
        "",
        "[executors.kimi]\nenabled = true\nbrief_max_words = 30\nforbidden_terms = [\"internal-codename\"]\n",
    );
    let w = World::with_config(&cfg);

    // A fresh skeleton keeps its placeholders, which the lint reports, so it cannot be committed as is.
    let s = new(&w, ID, BriefMode::Spike, None).expect("brief new");
    let text = std::fs::read_to_string(w.root().join(&s.path)).unwrap();
    assert!(text.contains("mode=SPIKE"), "{text}");
    let l = lint(&w, Some(ID), false, None);
    assert!(!l.ok);
    assert!(
        l.briefs[0].findings.iter().any(|f| f.rule == PLACEHOLDER_RULE),
        "{:?}",
        l.briefs[0].findings
    );
    assert_eq!(
        code(new(&w, ID, BriefMode::Full, None)),
        ErrorCode::DirtyTree,
        "an existing brief stays"
    );
    assert_eq!(
        code(new(&w, "G1-S2", BriefMode::Full, Some("nobody"))),
        ErrorCode::NotFound
    );

    // A brief that holds a secret: lint reports the class, commit refuses it, and no message echoes the value.
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    w.repo.write(
        &s.path,
        &brief_text(ID).replace("Everything else.", &format!("Everything else. token = {token}")),
    );
    let l = lint(&w, Some(ID), false, None);
    let secret: Vec<_> = l.briefs[0].findings.iter().filter(|f| f.rule == SECRET_RULE).collect();
    assert!(!secret.is_empty(), "{:?}", l.briefs[0].findings);
    assert!(secret.iter().all(|f| !f.message.contains(&token)));
    let e = err(commit(&w, &[ID]));
    assert_eq!(e.code, ErrorCode::SecretDetected);
    assert!(!e.message.contains(&token), "{}", e.message);

    // An executor brief: the executor's word limit and its forbidden terms apply (BR002, BR008).
    w.repo.write(
        &s.path,
        &brief_text(ID).replace("Everything else.", "Ask internal-codename first."),
    );
    let l = lint(&w, Some(ID), false, Some("kimi"));
    let rules: Vec<&str> = l.briefs[0].findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rules.contains(&"BR002") && rules.contains(&"BR008"), "{rules:?}");
    let mut i = BriefLintInput::default();
    i.id = Some(ID.into());
    i.executor = Some("nobody".into());
    assert_eq!(code(BriefLintOp::run(&w.ctx(), i).map(|o| o.0)), ErrorCode::NotFound);

    // --all lints every brief file but the template; the text form names each finding.
    w.repo.write(&s.path, &brief_text(ID));
    w.repo.write("docs/process/briefs/G1-S2.md", "no title\n");
    w.repo.write("docs/process/briefs/_TEMPLATE.md", "# <ID>: <title>\n");
    let all = lint(&w, None, true, None);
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
    let line = |text: &str| {
        serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}).to_string()
    };
    let transcript = w.repo.scratch().join("t.jsonl");
    std::fs::write(
        &transcript,
        format!(
            "{}\n{}\nnot json\n{}\n",
            line(&format!("Draft:\n```markdown\n{old}```\n")),
            line("unrelated text that is long enough to be read"),
            line(&format!("Final:\n\n```markdown\n{new}```\nDone.")),
        ),
    )
    .unwrap();
    let mut i = BriefShowInput::default();
    i.id = ID.into();
    i.from_transcript = Some(transcript.clone());
    let shown = BriefShowOp::run(&w.ctx(), i).expect("brief show --from-transcript").0;
    assert_eq!(shown.text, new);
    assert_eq!(shown.commit, None);
    let mut i = BriefShowInput::default();
    i.id = "G1-S2".into();
    i.from_transcript = Some(transcript);
    assert_eq!(code(BriefShowOp::run(&w.ctx(), i).map(|o| o.0)), ErrorCode::NotFound);
}
