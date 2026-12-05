//! Reviews, lane reports, questions, decisions, STATUS lines, queue notes and the plan: parsing, writing and
//! round trips.

use caster_contracts::config::ReviewSection;
use caster_contracts::flow::{Plan, PlannedSlice, ReviewPacket};
use caster_contracts::locale::Locale;
use caster_contracts::owner::{DecisionEntry, NewQuestion, QuestionOption, StatusEntry};
use caster_contracts::report::{Accepted, LaneReport};
use caster_contracts::review::{Decision, DecisionValue, Review, Severity, Verdict};
use caster_formats::{FormatError, decisions, plan, questions, queue, report, review, status};
use proptest::prelude::*;
use serde_json::json;

const REVIEW_MESSAGE: &str = include_str!("../../../fixtures/formats/review-message.md");
const REPORT: &str = include_str!("../../../fixtures/formats/report.txt");
const QUESTIONS: &str = include_str!("../../../fixtures/formats/questions.md");
const QUESTIONS_LEGACY: &str = include_str!("../../../fixtures/formats/questions-legacy.md");
const DECISIONS: &str = include_str!("../../../fixtures/formats/decisions.md");
const STATUS: &str = include_str!("../../../fixtures/formats/STATUS.md");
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

fn pt_br() -> Locale {
    let mut l = Locale::default();
    l.tag = "pt-BR".into();
    l.answer = "Resposta:".into();
    l.default = "Padrão".into();
    l.question = "Pergunta".into();
    l.context = "Contexto".into();
    l.options = "Opções".into();
    l.blocks = "Bloqueia".into();
    l.source = "Fonte".into();
    l.recommend = vec!["recomendo".into(), "recomendado".into()];
    l
}

fn legacy() -> Locale {
    let mut l = pt_br();
    l.tag = "legacy".into();
    l.default = "padrão".into();
    l
}

fn sample_review() -> Review {
    review::from_json(&review::extract_json(REVIEW_MESSAGE).unwrap()).unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// Reviews.

#[test]
fn review_extract_picks_the_last_review_block() {
    let v = review::extract_json(REVIEW_MESSAGE).unwrap();
    assert_eq!(v["id"], "G1-S2");
    let bare = "Here it is: {\"id\":\"G1-S4\",\"sha\":\"abc1234\",\"verdict\":\"merge\"} — done.";
    assert_eq!(review::extract_json(bare).unwrap()["id"], "G1-S4");
    let unlabelled = "```\n{\"id\":\"G1-S5\",\"verdict\":\"merge\"}\n```";
    assert_eq!(review::extract_json(unlabelled).unwrap()["id"], "G1-S5");
    assert_eq!(review::extract_json("no json here {at all}"), None);
    let only_other = "```json\n{\"a\": 1}\n```";
    assert_eq!(
        review::extract_json(only_other).unwrap(),
        json!({"a": 1}),
        "the last object when none is a review"
    );
}

#[test]
fn review_from_json_is_lenient() {
    let r = sample_review();
    assert_eq!(r.id, "G1-S2");
    assert_eq!(r.sha, "9c1e2d4f00112233445566778899aabbccddeef");
    assert_eq!(r.verdict, Verdict::MergeWithFixes, "\"Merge with fixes\"");
    assert_eq!(r.lenses.len(), 3);
    assert_eq!(r.findings[1].severity, Severity::Should, "\"should\"");
    assert_eq!(r.findings[1].line, Some(7), "a line number as a string");
    assert_eq!(
        r.findings[1].decision,
        Some(Decision::new(DecisionValue::Later, "")),
        "a string decision"
    );
    assert_eq!(review::undecided(&r), [1]);

    let lens_map = json!({"id":"X","sha":"abc1234","verdict":"rework","lenses":{"tests":7.6},
        "findings":[{"severity":"NICE","summary":"a"},{"severity":"MUST","summary":"b","line":0}],"also":"one note"});
    let r = review::from_json(&lens_map).unwrap();
    assert_eq!(r.lenses[0].name, "tests");
    assert_eq!(r.lenses[0].score, 8);
    assert_eq!(
        r.findings.iter().map(|f| f.n).collect::<Vec<_>>(),
        [1, 2],
        "numbered in order"
    );
    assert_eq!(r.findings[1].line, None);
    assert_eq!(r.also, ["one note"]);
}

#[test]
fn review_from_json_refusals() {
    assert!(matches!(
        review::from_json(&json!([1, 2])),
        Err(FormatError::Invalid(_))
    ));
    assert!(matches!(
        review::from_json(&json!({"contract":"caster.review/2","id":"X"})),
        Err(FormatError::Invalid(_))
    ));
    assert!(matches!(
        review::from_json(&json!({"id":"X","findings":[{"n":1},{"n":1}]})),
        Err(FormatError::Invalid(_))
    ));
    assert!(matches!(
        review::from_json(&json!({"id":"X","verdict":"ship it"})),
        Err(FormatError::Invalid(_))
    ));
}

#[test]
fn review_validate_against_config() {
    let r = sample_review();
    let cfg = ReviewSection::default();
    assert!(
        review::validate(&r, &cfg).is_empty(),
        "{:?}",
        review::validate(&r, &cfg)
    );
    let mut bad = r.clone();
    bad.lenses[0].score = 11;
    bad.lenses[1].name = "vibes".into();
    bad.sha.clear();
    let problems = review::validate(&bad, &cfg);
    assert_eq!(problems.len(), 3, "{problems:?}");
}

#[test]
fn review_markdown_round_trip() {
    let r = sample_review();
    let md = review::render_md(&r, &ReviewSection::default());
    assert!(md.starts_with("# G1-S2 blind review (9c1e2d4), sonnet\n"), "{md}");
    assert!(md.contains("Scores: correctness 8, tests 7, architecture 9 (24/30). Verdict: merge_with_fixes.\n"));
    assert!(md.contains("1. MUST src/config.rs:42 — An empty file is read as an error\n"));
    assert!(md.contains("2. SHOULD tests/cli.rs:7 — The entry test does not check the message -> LATER\n"));
    assert_eq!(review::parse_md(&md).unwrap(), r);
    assert_eq!(review::render_md_checked(&r, &ReviewSection::default()).unwrap(), md);
}

#[test]
fn review_decide_and_undecided() {
    let mut r = sample_review();
    assert_eq!(review::undecided(&r), [1]);
    review::decide(&mut r, 1, Decision::new(DecisionValue::Fix, "real bug")).unwrap();
    assert!(review::undecided(&r).is_empty());
    review::decide(&mut r, 2, Decision::new(DecisionValue::NoChange, "out of scope")).unwrap();
    assert_eq!(r.findings[1].decision.as_ref().unwrap().value, DecisionValue::NoChange);
    assert!(matches!(
        review::decide(&mut r, 9, Decision::new(DecisionValue::Fix, "")),
        Err(FormatError::NotFound(_))
    ));
    let md = review::render_md(&r, &ReviewSection::default());
    assert!(md.contains("-> FIX: real bug\n") && md.contains("-> NO CHANGE: out of scope\n"));
    assert_eq!(review::parse_md(&md).unwrap(), r);
}

#[test]
fn review_parse_md_errors() {
    assert!(matches!(review::parse_md(""), Err(FormatError::Missing(_))));
    assert!(matches!(
        review::parse_md("hello\n"),
        Err(FormatError::Syntax { line: 1, .. })
    ));
    let bad_scores = "# X blind review (abc1234), m\nScores: lots. Verdict: merge.\n";
    assert!(matches!(
        review::parse_md(bad_scores),
        Err(FormatError::Syntax { line: 2, .. })
    ));
}

#[test]
fn review_packet_prompt_is_claims_only() {
    let mut p = ReviewPacket::default();
    p.id = "G1-S2".into();
    p.sha = "9c1e2d4".into();
    p.base = "main".into();
    p.brief_path = "docs/process/briefs/G1-S2.md".into();
    p.brief_commit = "4be1c07".into();
    p.lenses = vec!["correctness".into(), "tests".into()];
    p.claims = vec!["The loader rejects unknown keys.".into()];
    let mut rep = LaneReport::default();
    rep.accepted = Accepted::Yes;
    rep.numbers = vec!["34 tests".into()];
    p.report = Some(rep);
    let prompt = review::packet_prompt(&p);
    assert_eq!(prompt, review::packet_prompt(&p), "deterministic");
    assert!(prompt.contains("git diff main..9c1e2d4"));
    assert!(prompt.contains("git show 4be1c07:docs/process/briefs/G1-S2.md"));
    assert!(prompt.contains("- The loader rejects unknown keys.\n"));
    assert!(prompt.contains("- The lane reports: 34 tests.\n"));
    assert!(prompt.contains("caster.review/1"));
}

// ---------------------------------------------------------------------------------------------------------------
// Lane reports.

#[test]
fn report_parses_the_fixture() {
    let r = report::parse_lane_report(REPORT, 10).unwrap();
    assert_eq!(r.slice, "G1-S2");
    assert_eq!(r.sha, "9c1e2d4");
    assert_eq!(r.accepted, Accepted::Yes);
    assert_eq!(r.changed, ["src/parser.rs", "tests/cli.rs"]);
    assert_eq!(r.numbers, ["p95 41 ms (bar 50)", "34 tests"]);
    assert!(r.deviations.is_empty() && r.open.is_empty());
    assert_eq!(r.gate, "passed full 3m12s");
}

#[test]
fn report_keys_are_lenient() {
    let text = "Some prose first.\n\n- **ID:** `G2-S1`\n- **SHA**: 0a1b2c3d\n- acceptance: Partly, the bar is missed\n\
                * Files: a.rs; b.rs\n* tests: 12 tests\n* Deviation: kept the old name\n* Open: CR caster-contracts::x: add y\n  DEP z\nNote: hello\n";
    let (r, problems) = report::parse_lane_report_with_problems(text, 10).unwrap();
    assert_eq!(r.slice, "G2-S1");
    assert_eq!(r.sha, "0a1b2c3d");
    assert_eq!(r.accepted, Accepted::Partly);
    assert_eq!(r.changed, ["a.rs", "b.rs"]);
    assert_eq!(r.numbers, ["12 tests"]);
    assert_eq!(r.deviations, ["kept the old name"]);
    assert_eq!(r.open, ["CR caster-contracts::x: add y DEP z"]);
    assert_eq!(problems, ["unknown key `Note`"]);
}

#[test]
fn report_limits_and_absence() {
    let long: String = (0..12).map(|i| format!("Numbers: n{i}\n")).collect();
    let long = format!("Slice: G1-S2\n{long}");
    assert!(matches!(
        report::parse_lane_report(&long, 10),
        Err(FormatError::Invalid(_))
    ));
    assert!(report::parse_lane_report(&long, 0).is_ok(), "0 is no limit");
    assert!(matches!(
        report::parse_lane_report("All done, thanks.", 10),
        Err(FormatError::Missing(_))
    ));
    let trailing = "Slice: G1-S2\nAccepted: no\n\nThanks for reading, this is not part of it.\nNor this.\n";
    let r = report::parse_lane_report(trailing, 2).unwrap();
    assert_eq!(r.accepted, Accepted::No);
    let (_, problems) =
        report::parse_lane_report_with_problems("Slice: X\nCommit: soon\nAccepted: maybe\n", 10).unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");
}

/// A report states its acceptance only with `Accepted:` lines whose first word is yes, partly or no, every one: a
/// missing or unreadable one leaves the default `no`, and a synonym (`none`, `passed`) is read but not stated.
#[test]
fn report_states_its_acceptance_only_with_a_readable_accepted_line() {
    let stated = |text: &str| report::parse_lane_report_stated(text, 10).unwrap();
    let (r, _, ok) = stated(REPORT);
    assert!(ok && r.accepted == Accepted::Yes);
    assert!(stated("Slice: G1-S2\nAccepted: Partly, the bar is missed\n").2);
    assert!(stated("Slice: G1-S2\nAccepted: no\n").2);
    let (r, problems, ok) = stated("Slice: G1-S2\nCommit: 9c1e2d4\nGate: passed full 1m\n");
    assert!(
        !ok && r.accepted == Accepted::No && problems.is_empty(),
        "missing: {problems:?}"
    );
    let (r, problems, ok) = stated("Slice: G1-S2\nAccepted: FIX 1-4, all applied\nGate: passed full 1m\n");
    assert!(!ok && r.accepted == Accepted::No, "unreadable");
    assert_eq!(problems, ["`Accepted:` is not yes, partly or no"]);
    let (r, _, ok) = stated("Slice: G1-S2\nAccepted: yes\nAcceptance: FIX 1-4\n");
    assert!(!ok && r.accepted == Accepted::Yes, "one unreadable line of two");
    let (r, problems, ok) = stated(
        "Slice: G1-S2
Accepted: none (all FIX items applied)
",
    );
    assert!(
        !ok && r.accepted == Accepted::No && problems.is_empty(),
        "a synonym is read, not stated"
    );
    let (r, _, ok) = stated(
        "Slice: G1-S2
Accepted: passed
",
    );
    assert!(!ok && r.accepted == Accepted::Yes);
}

#[test]
fn report_round_trip() {
    let r = report::parse_lane_report(REPORT, 10).unwrap();
    let text = report::render(&r);
    assert_eq!(report::parse_lane_report(&text, 8).unwrap(), r);
    assert_eq!(
        report::parse_lane_report(&report::render(&LaneReport::default()), 8).unwrap(),
        LaneReport::default()
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Questions.

#[test]
fn questions_parse_standard_layout() {
    let qs = questions::parse(QUESTIONS, &en());
    let ns: Vec<u32> = qs.iter().map(|q| q.n).collect();
    assert_eq!(ns, [4, 3, 2], "open first, newest first");
    let q3 = qs.iter().find(|q| q.n == 3).unwrap();
    assert_eq!(q3.group, "A. Blocks the milestone");
    assert_eq!(q3.title, "Retry policy");
    assert_eq!(q3.question, "How often does the client retry a failed upload?");
    assert_eq!(q3.context, "Uploads fail about once a day on the office network.");
    assert_eq!(q3.options.len(), 2);
    assert_eq!(
        (q3.options[0].key.as_str(), q3.options[0].text.as_str()),
        ("a", "never")
    );
    assert_eq!(q3.options[1].text, "three times with backoff");
    assert!(q3.options[1].recommended && !q3.options[0].recommended);
    assert_eq!(q3.default.as_deref(), Some("b"));
    assert_eq!(q3.blocks, ["G2-S4"]);
    assert_eq!(q3.source.as_deref(), Some("docs/design.md ~120"));
    assert!(q3.is_open());
    let q2 = qs.iter().find(|q| q.n == 2).unwrap();
    assert_eq!(q2.answer.as_deref(), Some("b, JSON lines"));
    assert_eq!(q2.source, None);
    let q4 = qs.iter().find(|q| q.n == 4).unwrap();
    assert_eq!(q4.group, "B. Later");
}

#[test]
fn questions_parse_legacy_layout() {
    let qs = questions::parse(QUESTIONS_LEGACY, &legacy());
    let get = |n: u32| qs.iter().find(|q| q.n == n).unwrap();
    assert_eq!(qs.len(), 3);
    assert_eq!(get(5).group, "A. Bloqueiam o marco");
    assert!(get(5).is_open());
    assert_eq!(get(5).options.len(), 2);
    assert!(get(5).options[0].recommended);
    assert_eq!(get(5).context, "O relatório sai em texto hoje.");
    assert_eq!(get(6).group, "");
    assert_eq!(questions::split_title(&get(6).title).1.as_deref(), Some("10-31"));
    assert!(get(6).is_open(), "one of two answers is empty");
    assert_eq!(get(7).answer.as_deref(), Some("medir de novo"));
    assert_eq!(
        get(7).default.as_deref(),
        Some("1"),
        "the or-form's first option is the default"
    );
    let body = questions::question_body(QUESTIONS_LEGACY, 6).unwrap();
    assert_eq!(questions::answer_slots(&body, &legacy()), ["sim", ""]);
    let p = questions::parse_item(&body, &legacy());
    assert_eq!(
        p.defaults_reply(6).as_deref(),
        Some("Question 6: I take the defaults: 1 sim.")
    );
}

#[test]
fn questions_add_round_trip() {
    let mut q = NewQuestion::default();
    q.group = "A. Blocks the milestone".into();
    q.title = "Cache size".into();
    q.question = "How large may the cache grow?".into();
    q.context = "It holds parsed configs.".into();
    let mut a = QuestionOption::default();
    a.key = "a".into();
    a.text = "64 MiB".into();
    let mut b = QuestionOption::default();
    b.key = "b".into();
    b.text = "unbounded".into();
    b.recommended = true;
    q.options = vec![a, b];
    q.default = Some("a".into());
    q.blocks = vec!["G2-S5".into(), "G2-S6".into()];
    q.source = Some("docs/cache.md ~10".into());

    let (text, n) = questions::add(QUESTIONS, &q, &en());
    assert_eq!(n, 5);
    let parsed = questions::parse(&text, &en());
    let got = parsed.iter().find(|x| x.n == 5).unwrap();
    assert_eq!(got.group, q.group);
    assert_eq!(got.title, q.title);
    assert_eq!(got.question, q.question);
    assert_eq!(got.context, q.context);
    assert_eq!(got.options, q.options);
    assert_eq!(got.default, q.default);
    assert_eq!(got.blocks, q.blocks);
    assert_eq!(got.source, q.source);
    assert!(got.is_open());
    // The new question sits at the end of group A, before group B.
    let at = text.find("### 5. Cache size").unwrap();
    assert!(at < text.find("## B. Later").unwrap() && at > text.find("### 2. Log format").unwrap());
    // Every other question is unchanged.
    assert_eq!(parsed.len(), 4);
    assert_eq!(questions::add_checked(QUESTIONS, &q, &en()).unwrap(), (text, 5));
}

#[test]
fn questions_add_new_group_and_empty_file() {
    let mut q = NewQuestion::default();
    q.title = "First".into();
    q.question = "Go?".into();
    let (text, n) = questions::add("", &q, &en());
    assert_eq!((text.as_str(), n), ("## 1. First\n**Question:** Go?\n**Answer:**\n", 1));
    q.group = "C. New group".into();
    q.title = "Second".into();
    let (text, n) = questions::add(&text, &q, &en());
    assert_eq!(n, 2);
    assert!(
        text.ends_with("**Answer:**\n\n## C. New group\n\n### 2. Second\n**Question:** Go?\n**Answer:**\n"),
        "{text}"
    );
    assert_eq!(questions::parse(&text, &en())[0].group, "C. New group");
}

#[test]
fn questions_answer_fills_then_replaces() {
    let text = questions::answer(QUESTIONS, 3, "b, with\na cap of 5", &en()).unwrap();
    assert!(text.contains("\n**Answer:** b, with a cap of 5\n"));
    let q3 = questions::parse(&text, &en()).into_iter().find(|q| q.n == 3).unwrap();
    assert_eq!(q3.answer.as_deref(), Some("b, with a cap of 5"));
    assert_eq!(
        text.len(),
        QUESTIONS.len() + " b, with a cap of 5".len(),
        "only the answer line changed"
    );

    let again = questions::answer(&text, 3, "a", &en()).unwrap();
    let q3 = questions::parse(&again, &en()).into_iter().find(|q| q.n == 3).unwrap();
    assert_eq!(q3.answer.as_deref(), Some("a"), "a second answer replaces the first");

    let legacy_once = questions::answer(QUESTIONS_LEGACY, 6, "não", &legacy()).unwrap();
    let body = questions::question_body(&legacy_once, 6).unwrap();
    assert_eq!(
        questions::answer_slots(&body, &legacy()),
        ["sim", "não"],
        "the first empty slot is filled"
    );

    assert!(matches!(
        questions::answer(QUESTIONS, 9, "x", &en()),
        Err(FormatError::NotFound(_))
    ));
    assert!(matches!(
        questions::answer(QUESTIONS, 3, "  ", &en()),
        Err(FormatError::Invalid(_))
    ));
    let crlf = QUESTIONS.replace('\n', "\r\n");
    let out = questions::answer(&crlf, 4, "yes", &en()).unwrap();
    assert!(out.contains("**Answer:** yes\r\n") && !out.replace("\r\n", "").contains('\n'));
}

#[test]
fn questions_pt_br_markers() {
    let text = "## A. Bloqueiam\n\n### 1. Formato\n**Pergunta:** Texto ou JSON?  **Opções:** (a) texto; (b) JSON (recomendado)\n**Padrão:** a   **Bloqueia:** G1-S3\n**Resposta:**\n";
    let qs = questions::parse(text, &pt_br());
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question, "Texto ou JSON?");
    assert!(qs[0].options[1].recommended);
    assert_eq!(qs[0].default.as_deref(), Some("a"));
    assert_eq!(qs[0].blocks, ["G1-S3"]);
    let answered = questions::answer(text, 1, "b", &pt_br()).unwrap();
    assert!(answered.ends_with("**Resposta:** b\n"));
}

#[test]
fn questions_board_html_escapes_and_marks() {
    let mut qs = questions::parse(QUESTIONS, &en());
    qs[0].title = "<script>alert(1)</script>".into();
    let html = questions::board_html(&qs, &en());
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("&lt;script&gt;") && !html.contains("<script>"));
    assert!(html.contains("2 open of 3"));
    assert!(html.contains("class=\"question answered\""));
    assert!(html.contains("<span class=\"rec\">recommended</span>"));
}

// ---------------------------------------------------------------------------------------------------------------
// Decisions, STATUS, queue.

fn entry() -> DecisionEntry {
    let mut e = DecisionEntry::default();
    e.date = "2026-11-01".into();
    e.question = Some(3);
    e.title = "Retry policy".into();
    e.choice = Some("b".into());
    e.text = "Three times with backoff".into();
    e.source = "owner prompt (session 1a2b3c)".into();
    e.affects = vec!["G2-S4".into(), "G2-S5".into()];
    e
}

#[test]
fn decisions_parse_and_append_round_trip() {
    let before = decisions::parse(DECISIONS);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].question, Some(2));
    assert_eq!(before[0].choice.as_deref(), Some("b"));
    assert_eq!(before[0].text, "JSON lines");
    assert_eq!(before[0].affects, ["G1-S3"]);
    assert_eq!(before[1].question, None);
    assert_eq!(before[1].choice, None);
    assert_eq!(before[1].text, "Keep the working name until the first release");
    assert!(before[1].affects.is_empty());

    let after = decisions::append(DECISIONS, &entry());
    assert!(decisions::is_append_only(DECISIONS, &after));
    let all = decisions::parse(&after);
    assert_eq!(all.len(), 3);
    assert_eq!(all[2], entry());
    assert_eq!(decisions::append_checked(DECISIONS, &entry()).unwrap(), after);
    assert!(after.ends_with(
        "\n\n## 2026-11-01 — Q3 Retry policy\nDecision: b — Three times with backoff. Source: owner prompt (session 1a2b3c). Affects: G2-S4, G2-S5.\n"
    ));
}

#[test]
fn decisions_append_only_detects_edits() {
    let after = decisions::append(DECISIONS, &entry());
    assert!(decisions::is_append_only(DECISIONS, DECISIONS));
    assert!(decisions::is_append_only("", &after));
    assert!(!decisions::is_append_only(
        DECISIONS,
        &after.replace("JSON lines", "plain text")
    ));
    assert!(
        !decisions::is_append_only(DECISIONS, &DECISIONS[..DECISIONS.len() - 10]),
        "a truncation"
    );
    assert!(!decisions::is_append_only("abc", "abcd"), "the last line was edited");
    assert!(
        decisions::is_append_only("abc\n\n", "abc\n## next"),
        "trailing blank lines may go"
    );
    let crlf_old = DECISIONS.replace('\n', "\r\n");
    let crlf_new = decisions::append(&crlf_old, &entry());
    assert!(crlf_new.ends_with("G2-S5.\r\n") && !crlf_new.replace("\r\n", "").contains('\n'));
    assert!(decisions::is_append_only(&crlf_old, &crlf_new));
    assert!(
        decisions::is_append_only(DECISIONS, &crlf_new),
        "line endings do not count as edits"
    );
}

#[test]
fn status_line_round_trip() {
    let mut e = StatusEntry::default();
    e.date = "2026-11-01".into();
    e.id = "G1-S2".into();
    e.executor = "claude".into();
    e.sha7 = "9c1e2d4".into();
    e.summary = "Parse the config file.".into();
    e.review_score = Some("47/60".into());
    e.fixed = 3;
    e.later = 1;
    let line = status::line(&e);
    assert_eq!(
        line,
        "- 2026-11-01 G1-S2 merged (claude 9c1e2d4): Parse the config file. Review 47/60; 3 fixed, 1 later."
    );
    e.summary = "Parse the config file".into();
    assert_eq!(status::parse_line(&line).unwrap(), e);
    assert_eq!(status::line_checked(&e).unwrap(), line);

    for l in STATUS.lines().filter(|l| l.starts_with("- ")) {
        let parsed = status::parse_line(l).unwrap();
        assert_eq!(status::line(&parsed), l);
    }
    let mut bare = e.clone();
    bare.executor.clear();
    bare.review_score = None;
    bare.fixed = 0;
    bare.later = 0;
    assert_eq!(
        status::line(&bare),
        "- 2026-11-01 G1-S2 merged (9c1e2d4): Parse the config file."
    );
    assert_eq!(status::parse_line(&status::line(&bare)).unwrap(), bare);
    assert_eq!(status::append("# Status\n", "- x"), "# Status\n- x\n");
    assert_eq!(status::append("# Status", "- x\n"), "# Status\n- x\n");
    assert_eq!(status::append("", "- x"), "- x\n");
}

#[test]
fn queue_note_and_parse() {
    assert_eq!(
        queue::note("14:05", "check the\nflaky test  again"),
        "- 14:05 check the flaky test again"
    );
    assert_eq!(
        queue::parse_line("- 14:05 check the flaky test again"),
        Some(("14:05".into(), "check the flaky test again".into()))
    );
    assert_eq!(queue::parse_line("- later: something"), None);
    assert_eq!(queue::parse_line("14:05 no dash"), None);
    assert_eq!(queue::note_checked("09:00", "ok").unwrap(), "- 09:00 ok");
}

// ---------------------------------------------------------------------------------------------------------------
// Plan.

#[test]
fn plan_parse_and_add_round_trip() {
    let p = plan::parse(PLAN).unwrap();
    assert_eq!(p.slice.len(), 2);
    assert_eq!(p.slice[0].touches, ["src/config.rs", "tests/cli.rs"]);
    assert_eq!(p.slice[1].gate, "milestone-1");

    let mut s = PlannedSlice::default();
    s.id = "G1-S4".into();
    s.title = "Quote \"this\" and a \\ backslash".into();
    s.depends = vec!["G1-S2".into()];
    s.executor = "claude".into();
    s.touches = vec!["src/**".into()];
    let text = plan::add(PLAN, &s).unwrap();
    assert!(text.starts_with(PLAN), "the existing text is kept as is");
    let again = plan::parse(&text).unwrap();
    assert_eq!(again.slice.len(), 3);
    assert_eq!(again.slice[2], s);

    assert!(
        matches!(plan::add(&text, &s), Err(FormatError::Invalid(_))),
        "planned twice"
    );
    let mut no_id = s.clone();
    no_id.id.clear();
    assert!(matches!(plan::add(PLAN, &no_id), Err(FormatError::Missing(_))));
    assert_eq!(plan::parse(&plan::render(&again).unwrap()).unwrap(), again);
    assert_eq!(plan::parse("").unwrap(), Plan::default());
}

#[test]
fn plan_refusals() {
    let dup = "[[slice]]\nid = \"A1-S1\"\n\n[[slice]]\nid = \"A1-S1\"\n";
    assert!(matches!(plan::parse(dup), Err(FormatError::Invalid(_))));
    let no_id = "[[slice]]\ntitle = \"x\"\n";
    assert!(matches!(plan::parse(no_id), Err(FormatError::Invalid(_))));
    let broken = "[[slice]]\nid = \"A1-S1\"\ntitle = \n";
    assert!(matches!(plan::parse(broken), Err(FormatError::Syntax { line: 3, .. })));
    assert!(matches!(
        plan::add(broken, &PlannedSlice::default()),
        Err(FormatError::Syntax { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// Round-trip properties.

fn word() -> impl Strategy<Value = String> {
    "[A-Za-z][A-Za-z0-9]{0,8}"
}

fn phrase() -> impl Strategy<Value = String> {
    proptest::collection::vec(word(), 1..6).prop_map(|w| w.join(" "))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn brief_render_parse_round_trip(
        title in phrase(),
        bodies in proptest::collection::vec(proptest::collection::vec(phrase(), 0..4), 1..6),
        effort in "[a-z]{0,6}",
    ) {
        let mut b = caster_contracts::flow::Brief::default();
        b.id = "G1-S2".into();
        b.title = title;
        b.executor = "claude".into();
        b.effort = effort;
        for (i, lines) in bodies.iter().enumerate() {
            let mut s = caster_contracts::flow::BriefSectionText::default();
            s.name = format!("Section {i}");
            s.body = lines.iter().map(|l| format!("{l}\n")).collect();
            b.sections.push(s);
        }
        let text = caster_formats::brief::render(&b);
        let parsed = caster_formats::brief::parse(&text).unwrap();
        prop_assert_eq!(caster_formats::brief::render(&parsed), text);
        prop_assert_eq!(parsed.title, b.title);
        prop_assert_eq!(parsed.sections.len(), b.sections.len());
    }

    #[test]
    fn review_markdown_round_trip_property(
        id in "[A-Z][0-9]-S[0-9]",
        sha in "[0-9a-f]{40}",
        scores in proptest::collection::vec(0u32..=10, 0..4),
        summaries in proptest::collection::vec(phrase(), 0..5),
        confirmed in phrase(),
    ) {
        let mut r = Review::default();
        r.id = id;
        r.sha = sha;
        r.reviewer = "model".into();
        r.confirmed = confirmed;
        r.verdict = Verdict::Merge;
        r.lenses = scores.iter().enumerate()
            .map(|(i, s)| caster_contracts::review::LensScore::new(format!("lens {i}"), *s)).collect();
        for (i, s) in summaries.iter().enumerate() {
            let mut f = caster_contracts::review::Finding::default();
            f.n = u32::try_from(i + 1).unwrap();
            f.severity = if i % 2 == 0 { Severity::Must } else { Severity::Nice };
            f.file = format!("src/f{i}.rs");
            f.line = (i % 3 != 0).then_some(u32::try_from(i).unwrap() + 1);
            f.summary = s.clone();
            f.evidence = format!("evidence {s}");
            if i % 2 == 1 {
                f.decision = Some(Decision::new(DecisionValue::Later, s.clone()));
            }
            r.findings.push(f);
        }
        let md = review::render_md(&r, &ReviewSection::default());
        prop_assert_eq!(review::parse_md(&md).unwrap(), r);
    }

    #[test]
    fn questions_add_parse_round_trip(
        title in phrase(),
        question in phrase(),
        options in proptest::collection::vec(phrase(), 0..4),
        group in proptest::option::of("[A-D]\\. [A-Za-z ]{1,12}[a-z]"),
    ) {
        let mut q = NewQuestion::default();
        q.title = title;
        q.question = format!("{question}?");
        q.group = group.unwrap_or_default();
        q.options = options.iter().enumerate().map(|(i, t)| {
            let mut o = QuestionOption::default();
            o.key = char::from(b'a' + u8::try_from(i).unwrap()).to_string();
            o.text = t.clone();
            o
        }).collect();
        let (text, n) = questions::add(QUESTIONS, &q, &en());
        let parsed = questions::parse(&text, &en());
        let got = parsed.iter().find(|x| x.n == n).unwrap();
        prop_assert_eq!(&got.title, &q.title);
        prop_assert_eq!(&got.question, &q.question);
        prop_assert_eq!(&got.options, &q.options);
        prop_assert_eq!(parsed.len(), 4);
    }

    #[test]
    fn plan_add_parse_round_trip(
        id in "[A-Z][0-9]-S[0-9]{1,2}",
        title in "[ -~]{0,30}",
        touches in proptest::collection::vec("[a-z/*.]{1,12}", 0..4),
    ) {
        prop_assume!(id != "G1-S2" && id != "G1-S3");
        let mut s = PlannedSlice::default();
        s.id = id;
        s.title = title;
        s.touches = touches;
        prop_assume!(caster_formats::secrets::scan(&s.title).is_empty());
        let text = plan::add(PLAN, &s).unwrap();
        let p = plan::parse(&text).unwrap();
        prop_assert_eq!(p.slice.last().unwrap(), &s);
    }
}

#[test]
fn review_minimal_round_trip() {
    let mut r = Review::default();
    r.id = "G3-S1".into();
    let md = review::render_md(&r, &ReviewSection::default());
    assert_eq!(
        md,
        "# G3-S1 blind review (-)\n\nScores: (0/0). Verdict: rework.\nConfirmed:\n"
    );
    assert_eq!(review::parse_md(&md).unwrap(), r);
    let with_ref = "# G3-S1 blind review (abc1234, worktree-agent-1), model\nScores: (0/0). Verdict: merge.\n";
    let parsed = review::parse_md(with_ref).unwrap();
    assert_eq!(
        (parsed.sha.as_str(), parsed.r#ref.as_str(), parsed.reviewer.as_str()),
        ("abc1234", "worktree-agent-1", "model")
    );
    let again = review::render_md(&parsed, &ReviewSection::default());
    assert!(
        again.starts_with(
            "# G3-S1 blind review (abc1234, worktree-agent-1), model
"
        ),
        "{again}"
    );
    assert_eq!(parsed.verdict, Verdict::Merge);
}

#[test]
fn plan_toml_roundtrips_class_request_route() {
    let mut s = PlannedSlice::default();
    s.id = "G1-S4".into();
    s.title = "Routed".into();
    s.class = "ui".into();
    s.request = "R7".into();
    let mut route = caster_contracts::flow::SliceRoute::default();
    route.rule = "class paths".into();
    route.why = "touches the ui paths".into();
    s.route = Some(route);
    let text = plan::add(PLAN, &s).unwrap();
    assert_eq!(plan::parse(&text).unwrap().slice[2], s);
    // Without the fields the table is what 0.2 wrote: no new key appears, and an old plan loads with defaults.
    let mut plain = PlannedSlice::default();
    plain.id = "G1-S5".into();
    let text = plan::add(PLAN, &plain).unwrap();
    assert!(!text.contains("class") && !text.contains("request") && !text.contains("route"));
    assert!(plan::parse(PLAN).unwrap().slice[0].route.is_none());
}

#[test]
fn plan_toml_roundtrips_a_charter_slice_goal_and_reads_a_plan_without_one() {
    // A plan as a hire wrote it before slices had goals: no `goal` key anywhere.
    let before = "[[slice]]\nid = \"HQ0-S1\"\ntitle = \"Instrument run-checks: tools/proof/run-checks\"\ndepends = []\n\
                  executor = \"claude\"\ngate = \"\"\ntouches = []\n\n[[slice]]\nid = \"ALP0-S1\"\n\
                  title = \"Research\"\ndepends = [\"HQ0-S1\"]\nexecutor = \"claude\"\ngate = \"\"\ntouches = []\n\
                  class = \"core\"\nroute = { rule = \"named\", why = \"the request names it\" }\n";
    let old = plan::parse(before).unwrap();
    assert_eq!(old.slice.len(), 2);
    assert!(old.slice.iter().all(|s| s.goal.is_empty()), "{old:?}");
    assert_eq!(old.slice[1].route.as_ref().unwrap().rule, "named");

    // A goal over several lines, with what TOML must escape, lands inside its own `[[slice]]` and reads back as is.
    let mut s = PlannedSlice::default();
    s.id = "ALP0-S2".into();
    s.title = "Canon".into();
    s.depends = vec!["ALP0-S1".into()];
    s.goal = "Write canon/charter.md from the dossier.\n\n\"Quoted\", a \\ backslash, ''' and \"\"\" too.\n\
              [[slice]]\nid = \"X1-S1\""
        .into();
    let mut route = caster_contracts::flow::SliceRoute::default();
    route.rule = "named".into();
    route.why = "after the goal".into();
    s.route = Some(route);
    let text = plan::add(before, &s).unwrap();
    assert!(text.starts_with(before), "the existing text is kept as is");
    let again = plan::parse(&text).unwrap();
    assert_eq!(again.slice.len(), 3, "{text}");
    assert_eq!(again.slice[2], s, "{text}");
    assert_eq!(plan::parse(&plan::render(&again).unwrap()).unwrap(), again);
    // A plan file with `\r\n` line breaks keeps them inside the multi-line string; the goal reads the same.
    let crlf = plan::add(&before.replace('\n', "\r\n"), &s).unwrap();
    assert_eq!(plan::parse(&crlf).unwrap().slice[2], s, "{crlf}");
    // A slice with no goal writes no `goal` key, as before.
    let mut plain = PlannedSlice::default();
    plain.id = "ALP0-S3".into();
    assert!(!plan::add(before, &plain).unwrap().contains("goal"));
}

#[test]
fn plan_toml_roundtrips_rebaseline() {
    // The items a slice rebaselines (specialists §6.5) land inside its own `[[slice]]`, before the inline route, and
    // read back as they were written.
    let mut s = PlannedSlice::default();
    s.id = "ALP1-S2".into();
    s.title = "Move the reference".into();
    s.class = "core".into();
    s.rebaseline = vec!["alpha.range".into(), "alpha.replay".into()];
    let mut route = caster_contracts::flow::SliceRoute::default();
    route.rule = "named".into();
    route.why = "the request names it".into();
    s.route = Some(route);
    let text = plan::add(PLAN, &s).unwrap();
    assert!(text.starts_with(PLAN), "the existing text is kept as is");
    assert!(
        text.contains("rebaseline = [\"alpha.range\", \"alpha.replay\"]\nroute = "),
        "{text}"
    );
    let again = plan::parse(&text).unwrap();
    assert_eq!(again.slice.last(), Some(&s), "{text}");
    assert_eq!(plan::parse(&plan::render(&again).unwrap()).unwrap(), again);
    // A slice with none writes no `rebaseline` key, so a plan stays what 0.2 reads; one without the key loads empty.
    let mut plain = PlannedSlice::default();
    plain.id = "ALP1-S3".into();
    assert!(!plan::add(PLAN, &plain).unwrap().contains("rebaseline"));
    assert!(plan::parse(PLAN).unwrap().slice.iter().all(|s| s.rebaseline.is_empty()));
}
