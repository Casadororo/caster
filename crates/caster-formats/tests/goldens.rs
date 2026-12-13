//! Goldens: one snapshot per format, rendered from the fixtures in `fixtures/formats/`.

use caster_contracts::config::{BriefSection, ReviewSection};
use caster_contracts::flow::{PacketAffected, PacketRubricItem, PlannedSlice, ReviewPacket};
use caster_contracts::locale::Locale;
use caster_contracts::owner::{DecisionEntry, NewQuestion, QuestionOption, StatusEntry};
use caster_formats::brief::{self, LintCtx};
use caster_formats::{decisions, plan, questions, queue, report, review, secrets, status};

const BRIEF: &str = include_str!("../../../fixtures/formats/brief.md");
const REVIEW_MESSAGE: &str = include_str!("../../../fixtures/formats/review-message.md");
const REPORT: &str = include_str!("../../../fixtures/formats/report.txt");
const QUESTIONS: &str = include_str!("../../../fixtures/formats/questions.md");
const QUESTIONS_LEGACY: &str = include_str!("../../../fixtures/formats/questions-legacy.md");
const DECISIONS: &str = include_str!("../../../fixtures/formats/decisions.md");
const PLAN: &str = include_str!("../../../fixtures/formats/plan.toml");

fn en() -> Locale {
    let mut l = Locale::default();
    l.tag = "en".into();
    l.answer = "Answer".into();
    l.default = "Default".into();
    l.question = "Question".into();
    l.context = "Context".into();
    l.options = "Options".into();
    l.blocks = "Blocks".into();
    l.source = "Source".into();
    l.recommend = vec!["recommended".into()];
    l
}

fn legacy() -> Locale {
    let mut l = Locale::default();
    l.tag = "legacy".into();
    l.answer = "Resposta".into();
    l.default = "padrão".into();
    l.question = "Pergunta".into();
    l.context = "Contexto".into();
    l.options = "Opções".into();
    l.blocks = "Bloqueia".into();
    l.source = "Fonte".into();
    l.recommend = vec!["recomendo".into()];
    l
}

fn sample_review() -> caster_contracts::review::Review {
    review::from_json(&review::extract_json(REVIEW_MESSAGE).unwrap()).unwrap()
}

#[test]
fn golden_brief_parsed() {
    insta::assert_json_snapshot!(brief::parse(BRIEF).unwrap());
}

#[test]
fn golden_brief_lint_findings() {
    // A brief that breaks every rule once.
    let text = "# BAD: A brief\n<!-- caster mode=FULL executor=claude -->\n## Goal\nKeep going with more words \
                than the limit allows here.\n\n## Code map\n- the parser\n\n\
                ## Acceptance\n```acceptance\nrun: curl example.com\nbar: p95_ms <= 50\n\
                proof: alpha.capture scene=-rf\n```\n";
    let b = brief::parse(text).unwrap();
    let mut cfg = BriefSection::default();
    cfg.max_words = 10;
    let is_id = |s: &str| s.starts_with('G');
    let mut lc = LintCtx::new(&is_id);
    lc.file_id = Some("G1-S2");
    let required = ["alpha.style".to_string()];
    lc.required = Some(&required);
    insta::assert_json_snapshot!(brief::lint(&b, &cfg, &lc));
}

#[test]
fn golden_review_markdown() {
    insta::assert_snapshot!(review::render_md(&sample_review(), &ReviewSection::default()));
}

#[test]
fn golden_review_json() {
    insta::assert_json_snapshot!(sample_review());
}

#[test]
fn golden_review_packet_prompt() {
    let mut p = ReviewPacket::default();
    p.id = "G1-S2".into();
    p.sha = "9c1e2d4".into();
    p.base = "main".into();
    p.brief_path = "docs/process/briefs/G1-S2.md".into();
    p.brief_commit = "4be1c07".into();
    p.lenses = ReviewSection::default().lenses;
    p.claims = vec![
        "The loader rejects unknown keys.".into(),
        "An empty file gives the defaults.".into(),
    ];
    p.report = Some(report::parse_lane_report(REPORT, 10).unwrap());
    insta::assert_snapshot!(review::packet_prompt(&p));
}

/// The proof part of a packet prompt (docs/design/specialists.md §5.3, §7.4, §7.8): the rubric, the evidence and the
/// affected items, in that order after the claims, every lane-written text quoted as data (a newline and a bidi
/// control shown as `?`).
#[test]
fn golden_review_packet_prompt_with_proof() {
    use caster_contracts::review::Severity;
    let mut p = ReviewPacket::default();
    p.id = "DOC1-S1".into();
    p.sha = "9c1e2d4".into();
    p.base = "main".into();
    p.lenses = vec!["look".into(), "correctness".into()];
    p.claims = vec!["The guide renders.".into()];
    let mut r = PacketRubricItem::default();
    r.id = "alpha.edge".into();
    r.specialist = "alpha".into();
    r.question = "Is the edge\nvisible \u{202e}at 1\u{3164}px?".into();
    r.golden = "specialists/alpha/proof/golden/g.png".into();
    let mut r2 = PacketRubricItem::default();
    r2.id = "alpha.tone".into();
    r2.specialist = "alpha".into();
    r2.question = "Does the tone read \"calm\"?".into();
    r2.severity = Severity::Nice;
    p.rubric = vec![r, r2];
    let mut files = std::collections::BTreeMap::new();
    files.insert("specialists/alpha/proof/golden/g.png".to_string(), "1".repeat(64));
    files.insert("alpha.style@scene=a/manifest.json".to_string(), "2".repeat(64));
    files.insert("alpha.style@scene=a/shot.png".to_string(), "3".repeat(64));
    files.insert("alpha.style@scene=a/result.json".to_string(), "4".repeat(64));
    (p.evidence, _) = review::packet_evidence(&files);
    p.evidence_unlisted = 2;
    let mut a = PacketAffected::default();
    a.item = "beta.budget".into();
    a.specialist = "beta".into();
    p.affected = vec![a];
    insta::assert_snapshot!(review::packet_prompt(&p));
}

/// A rubric with no evidence copy names the tree at the reviewed commit as the evidence (acceptance pass 12: a reviewer
/// told only to answer "from the evidence", with none named, could not tell an item the tree answers).
#[test]
fn review_packet_prompt_names_the_tree_as_evidence_without_a_copy() {
    let mut p = ReviewPacket::default();
    p.id = "SUM0-S5".into();
    p.sha = "a3b4c3d".into();
    let mut r = PacketRubricItem::default();
    r.id = "summary.mean".into();
    r.specialist = "summary".into();
    r.question = "Is the mean readable?".into();
    p.rubric = vec![r];
    let prompt = review::packet_prompt(&p);
    assert!(
        prompt.contains("Each asks about the tree at a3b4c3d, whatever the change touched."),
        "{prompt}"
    );
    assert!(
        prompt.contains("which you read and do not run, and no evidence copy comes with this review."),
        "{prompt}"
    );
    assert!(!prompt.contains("Evidence: the engine's read-only copy"), "{prompt}");
}

#[test]
fn golden_lane_report() {
    let r = report::parse_lane_report(REPORT, 10).unwrap();
    insta::assert_snapshot!(report::render(&r));
}

#[test]
fn golden_questions_added() {
    let mut q = NewQuestion::default();
    q.group = "B. Later".into();
    q.title = "Cache size".into();
    q.question = "How large may the cache grow?".into();
    q.context = "It holds parsed configs.".into();
    q.options = ["64 MiB", "unbounded"]
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut o = QuestionOption::default();
            o.key = ["a", "b"][i].into();
            o.text = (*t).into();
            o.recommended = i == 0;
            o
        })
        .collect();
    q.default = Some("a".into());
    q.blocks = vec!["G2-S5".into()];
    q.source = Some("docs/cache.md ~10".into());
    let (text, _) = questions::add(QUESTIONS, &q, &en());
    let text = questions::answer(&text, 4, "Yes, keep it.", &en()).unwrap();
    insta::assert_snapshot!(text);
}

#[test]
fn golden_questions_parsed() {
    insta::assert_json_snapshot!(questions::parse(QUESTIONS, &en()));
}

#[test]
fn golden_questions_legacy_parsed() {
    insta::assert_json_snapshot!(questions::parse(QUESTIONS_LEGACY, &legacy()));
}

#[test]
fn golden_questions_board() {
    insta::assert_snapshot!(questions::board_html(&questions::parse(QUESTIONS, &en()), &en()));
}

#[test]
fn golden_decisions_appended() {
    let mut e = DecisionEntry::default();
    e.date = "2026-11-01".into();
    e.question = Some(3);
    e.title = "Retry policy".into();
    e.choice = Some("b".into());
    e.text = "Three times with backoff".into();
    e.source = "owner prompt (session 1a2b3c)".into();
    e.affects = vec!["G2-S4".into()];
    insta::assert_snapshot!(decisions::append(DECISIONS, &e));
}

#[test]
fn golden_status_and_queue_lines() {
    let mut e = StatusEntry::default();
    e.date = "2026-11-01".into();
    e.id = "G1-S2".into();
    e.executor = "claude".into();
    e.sha7 = "9c1e2d4".into();
    e.summary = "Parse the config file".into();
    e.review_score = Some("47/60".into());
    e.fixed = 3;
    e.later = 1;
    let text = format!(
        "{}\n{}\n",
        status::line(&e),
        queue::note("14:05", "Check the flaky upload test")
    );
    insta::assert_snapshot!(text);
}

#[test]
fn golden_plan_added() {
    let mut s = PlannedSlice::default();
    s.id = "G1-S4".into();
    s.title = "Retry failed uploads".into();
    s.depends = vec!["G1-S2".into()];
    s.executor = "claude".into();
    s.touches = vec!["src/upload.rs".into()];
    insta::assert_snapshot!(plan::add(PLAN, &s).unwrap());
}

#[test]
fn golden_secret_scan_and_redaction() {
    // Assembled at run time; the snapshot holds the classes and the redacted text only.
    let text = format!(
        "token: {}\nAuthorization: {} {}\nplain line\nclone https://ci:{}@example.com/r.git\n",
        format_args!("ghp_{}", "aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW1xY12AB"),
        "Bearer",
        "aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW1xY",
        "s3cr3tPassw0rd"
    );
    let hits = secrets::scan(&text);
    insta::assert_snapshot!(format!(
        "{}\n---\n{}",
        serde_json::to_string_pretty(&hits).unwrap(),
        secrets::redact(&text)
    ));
}
