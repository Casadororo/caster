use super::*;
use caster_op::fakes::{GitTestEnv, git_test_env};
use proptest::prelude::*;
use proptest::string::string_regex;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn grammar(track: &str, step: &str, sep: &str, step_required: bool) -> Result<IdGrammar, CasterError> {
    let mut c = IdsSection::default();
    c.track = track.into();
    c.step = step.into();
    c.separator = sep.into();
    c.step_required = step_required;
    IdGrammar::from_cfg(&c)
}

fn known(g: &IdGrammar, ids: &[&str]) -> Ids {
    let src = KnownSources {
        plan: ids.iter().map(|s| (*s).to_string()).collect(),
        ..KnownSources::default()
    };
    Ids::from_sources(g, &src)
}

fn raws(ids: Vec<SliceId>) -> Vec<String> {
    ids.into_iter().map(|i| i.raw).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Ported from the legacy terminal UI's work map (the grammar parts), under the same names.

#[test]
fn short_group_and_natural_order() {
    let g = IdGrammar::default();
    let id = |s: &str| g.parse(s).unwrap();
    assert_eq!(short(&id("G28-E6B")), "E6B");
    assert_eq!(short(&id("D1")), "D1");
    assert_eq!(id("G28-E6B").track, "G28");
    assert_eq!(id("G28-E6B").step.as_deref(), Some("E6B"));
    assert_eq!(id("D1").track, "D1", "a track-only ID is its own track");
    let mut v: Vec<SliceId> = ["G30-W10", "G30-W9", "G28-E3C", "G28-E3", "G28-E4", "G28-E3B"]
        .iter()
        .map(|s| id(s))
        .collect();
    v.sort_by_key(|i| g.sort_key(i));
    assert_eq!(raws(v), ["G28-E3", "G28-E3B", "G28-E3C", "G28-E4", "G30-W9", "G30-W10"]);
    let mut v: Vec<SliceId> = ["G2-S1", "G2", "G10-A1", "D1"].iter().map(|s| id(s)).collect();
    v.sort_by_key(|i| g.sort_key(i));
    assert_eq!(
        raws(v),
        ["D1", "G2", "G2-S1", "G10-A1"],
        "a track-only ID first, tracks in number order"
    );
}

#[test]
fn refs_find_short_and_full_ids() {
    let g = IdGrammar::default();
    let ids = known(&g, &["G28-E6B", "G21-S2", "D1", "G30-W3"]);
    assert_eq!(
        raws(ids.find_known(&g, "finish the E6B, E3C and K2 merges; then S2")),
        ["G28-E6B", "G21-S2"]
    );
    assert_eq!(
        raws(ids.find_known(&g, "D1 and G30-W3 (W3, the pump) before W5")),
        ["D1", "G30-W3"]
    );
    let src = KnownSources {
        plan: vec!["G30-W5".into()],
        briefs: vec!["G28-E6B".into(), "README".into()],
        trailers: vec!["G21-S2".into()],
        ledger: vec!["D1".into(), "G30-W3".into()],
    };
    let ids = Ids::from_sources(&g, &src);
    assert_eq!(ids.len(), 5, "README is not an ID");
    assert_eq!(
        raws(ids.find_known(&g, "before the W5")),
        ["G30-W5"],
        "a planned slice is known"
    );
    assert!(ids.find_known(&g, "Q21 and 4bac125b").is_empty());
}

#[test]
fn a_shared_short_id_names_neither_slice() {
    let g = IdGrammar::default();
    let mut ids = known(&g, &["G21-S1", "G30-S1", "G28-E6B"]);
    assert!(ids.is_ambiguous("S1"));
    assert_eq!(
        raws(ids.find_known(&g, "merge S1 and E6B")),
        ["G28-E6B"],
        "S1 could be either"
    );
    assert_eq!(raws(ids.find_known(&g, "G30-S1 then G21-S1")), ["G30-S1", "G21-S1"]);
    ids.insert(g.parse("G29-E6B").unwrap());
    assert!(ids.is_ambiguous("E6B"), "a planned slice shares it too");
    assert!(ids.find_known(&g, "E6B").is_empty());
    assert_eq!(raws(ids.find_known(&g, "G28-E6B")), ["G28-E6B"]);
}

// ---------------------------------------------------------------------------------------------------------------
// The known set.

#[test]
fn known_set_ignores_ordinary_tokens() {
    let g = IdGrammar::default();
    let body = "Read UTF8 names, check SHA256 sums and speak HTTP2.\n\nG1-S2: the parser";
    assert_eq!(
        g.find_all(body),
        ["UTF8", "SHA256", "HTTP2", "G1-S2"],
        "the grammar only proposes"
    );
    let ids = known(&g, &["G1-S2"]);
    assert_eq!(
        raws(ids.find_known(&g, body)),
        ["G1-S2"],
        "unknown candidates name no slice"
    );
    let ids = known(&g, &["G1-S2", "HTTP2"]);
    assert_eq!(raws(ids.find_known(&g, body)), ["HTTP2", "G1-S2"], "a known one does");
    assert!(ids.contains("HTTP2") && !ids.contains("UTF8"));
    assert_eq!(ids.get("G1-S2").and_then(|i| i.step.clone()).as_deref(), Some("S2"));
    assert!(
        raws(ids.find_known(&g, "g1-s2 G1-S2x G1S2")).is_empty(),
        "token boundaries"
    );
}

#[test]
fn case_collisions_by_review_key() {
    let g = grammar("[A-Za-z]+[0-9]+", "[A-Z][A-Z0-9]*", "-", false).unwrap();
    let ids = known(&g, &["ab1", "AB1", "Ab1-S1", "AB1-S1", "C2"]);
    assert_eq!(
        ids.case_collisions(&g),
        vec![
            ("AB1".to_string(), "ab1".to_string()),
            ("AB1-S1".to_string(), "Ab1-S1".to_string())
        ]
    );
    let d = IdGrammar::default();
    assert!(known(&d, &["G1-S1", "G1-S2", "G10-S1"]).case_collisions(&d).is_empty());
    assert!(Ids::default().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// The grammar.

#[test]
fn default_grammar_compiles_to_both_forms() {
    let g = IdGrammar::default();
    assert_eq!(
        g.to_ere(),
        "(^|[^A-Za-z0-9])([A-Z]+[0-9]+)(-([A-Z][A-Z0-9]*))?([^A-Za-z0-9]|$)"
    );
    let id = g.parse("G2-S1").unwrap();
    assert_eq!((id.track.as_str(), id.step.as_deref()), ("G2", Some("S1")));
    assert!(g.is_id("D1") && g.is_id("G3-E2B"));
    assert!(!g.is_id("G3-") && !g.is_id("g3") && !g.is_id("G3-S1 "));
    assert!(g.is_step("E2B") && !g.is_step("2B"));
    assert_eq!(g.separator(), "-");
    assert!(!g.step_required());
    assert_eq!(g.review_key(&id), "g2-s1");
    assert!(g.glob_match("G2-*", &id) && !g.glob_match("G3-*", &id) && !g.glob_match("G2-[", &id));
    assert!(g.glob_match("G{1,2}-S?", &id));
}

#[test]
fn step_required_and_multi_character_separator() {
    let g = grammar("[A-Z]{2}[0-9]+", "[A-Z][0-9]*", ".-", true).unwrap();
    assert!(g.is_id("AB12.-X3"));
    assert!(!g.is_id("AB12") && !g.is_id("AB12-X3") && !g.is_id("AB12x-X3"));
    assert_eq!(g.find_all("see AB12.-X3, AB12 and AB1.-Y"), ["AB12.-X3", "AB1.-Y"]);
    assert_eq!(
        g.to_ere(),
        "(^|[^A-Za-z0-9])([A-Z]{2}[0-9]+)\\.-([A-Z][0-9]*)([^A-Za-z0-9]|$)"
    );
    let id = g.parse("AB12.-X3").unwrap();
    assert_eq!(g.review_key(&id), "ab12.-x3");
    let mut c = IdsSection::default();
    c.review_key = "{track}/{step|upper}".into();
    let g = IdGrammar::from_cfg(&c).unwrap();
    assert_eq!(
        g.review_key(&g.parse("G1-S2").unwrap()),
        "G1_S2",
        "a path separator becomes _"
    );
}

#[test]
fn patterns_outside_the_subset_are_config_invalid() {
    for bad in [
        r"\d+",
        r"[A-Z]\w",
        "(?i)G[0-9]",
        "^G[0-9]",
        "G[0-9]$",
        "G.",
        "[^A]1",
        "A*",
        "",
        "(A|)1",
        "Ä1",
        "A 1",
        "A{2,1}",
        "A{300}",
        "A+?",
        "[[:alpha:]]1",
        "[A--Z]1",
        r"(A)\1",
        "A)",
        "(A",
        "[A",
        "A]",
        "[]",
        "A{,2}",
    ] {
        let e = grammar(bad, "[A-Z][A-Z0-9]*", "-", false).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{bad:?}");
        assert!(e.message.starts_with("ids.track: "), "{bad:?}: {}", e.message);
        assert_eq!(
            e.remediation.and_then(|r| r.command).as_deref(),
            Some("caster config explain ids.track")
        );
    }
    let e = grammar("[A-Z]+[0-9]+", r"\d", "-", false).unwrap_err();
    assert!(e.message.starts_with("ids.step: "), "{}", e.message);
    let e = grammar("[A-Z]+[0-9]+", "[A-Z]+", "", false).unwrap_err();
    assert!(e.message.starts_with("ids.separator: "), "{}", e.message);
    for key in ["{step}", "{id|title}", "{name}", "{id", "id}"] {
        let mut c = IdsSection::default();
        c.review_key = key.into();
        let e = IdGrammar::from_cfg(&c).unwrap_err();
        assert!(e.message.starts_with("ids.review_key: "), "{key}: {}", e.message);
    }
    for good in [
        "(G|H)[0-9]{1,2}",
        "[A-Z]+[0-9]+",
        r"A\.B[0-9]",
        "[A-Z-]+[0-9]",
        "R[0-9]{3}",
    ] {
        assert!(grammar(good, "[A-Z][A-Z0-9]*", "-", false).is_ok(), "{good}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The property test: the Rust form and `git log -E --grep` agree, with real git as the oracle.

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("git runs");
    assert!(
        out.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Which of `messages` `git log -E --grep=<ere>` matches: one commit per message, made in one fast-import.
fn git_matches(env: &GitTestEnv, scratch: &Path, ere: &str, messages: &[String]) -> Vec<bool> {
    let repo = scratch.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run(env.git(&repo).args(["init", "-q"]));
    let mut stream = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        write!(
            stream,
            "commit refs/heads/main\nmark :{}\ncommitter T <t@example.invalid> {} +0000\ndata {}\n",
            i + 1,
            1_700_000_000 + i,
            m.len()
        )
        .unwrap();
        stream.extend_from_slice(m.as_bytes());
        stream.push(b'\n');
    }
    let marks = scratch.join("marks");
    let mut child = env
        .git(&repo)
        .args(["fast-import", "--quiet", &format!("--export-marks={}", marks.display())])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&stream).unwrap();
    assert!(child.wait().unwrap().success(), "fast-import failed");
    let mut index: HashMap<String, usize> = HashMap::new();
    for line in std::fs::read_to_string(&marks).unwrap().lines() {
        let (mark, sha) = line.split_once(' ').unwrap();
        let n: usize = mark.trim_start_matches(':').parse().unwrap();
        index.insert(sha.trim().to_string(), n - 1);
    }
    let mut hit = vec![false; messages.len()];
    let log = run(env
        .git(&repo)
        .args(["log", "-E", &format!("--grep={ere}"), "--format=%H", "main"]));
    for sha in log.lines() {
        hit[index[sha.trim()]] = true;
    }
    hit
}

fn check_agreement(g: &IdGrammar, ids: &[String], messages: &[String]) {
    for id in ids {
        assert!(g.is_id(id), "the Rust form rejects the generated ID {id:?}");
    }
    let all: Vec<String> = ids.iter().chain(messages).cloned().collect();
    let tmp = tempfile::tempdir().unwrap();
    let env = git_test_env(tmp.path());
    let git = git_matches(&env, tmp.path(), &g.to_ere(), &all);
    for (i, m) in all.iter().enumerate() {
        let rust = !g.find_all(m).is_empty();
        assert_eq!(
            rust,
            git[i],
            "Rust says {rust}, git says {} for {m:?} (ERE {})",
            git[i],
            g.to_ere()
        );
        if i < ids.len() {
            assert!(git[i], "git rejects the generated ID {m:?}");
        }
    }
}

/// An ID from track and step strategies: the track, then the separator and a step (or, when the step is
/// optional, sometimes nothing).
fn id_strategy(track: &str, step: &str, sep: &'static str, step_required: bool) -> impl Strategy<Value = String> {
    let step = string_regex(step).unwrap();
    let step = if step_required {
        step.prop_map(Some).boxed()
    } else {
        proptest::option::of(step).boxed()
    };
    (string_regex(track).unwrap(), step).prop_map(move |(t, s)| match s {
        Some(s) => format!("{t}{sep}{s}"),
        None => t,
    })
}

/// A message around an ID: up to three characters on each side, some of which break the token boundary.
fn around(id: impl Strategy<Value = String>) -> impl Strategy<Value = String> {
    let edge = || string_regex("[a-zA-Z0-9 ._:/(),-]{0,3}").unwrap();
    (edge(), id, edge()).prop_map(|(a, id, b)| format!("{a}{id}{b}"))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3, ..ProptestConfig::default() })]

    #[test]
    fn grammar_agrees_with_git_log_grep(
        ids in proptest::collection::vec(id_strategy("[A-Z]{1,3}[0-9]{1,3}", "[A-Z][A-Z0-9]{0,3}", "-", false), 260),
        texts in proptest::collection::vec(around(id_strategy("[A-Z]{1,2}[0-9]{1,2}", "[A-Z][A-Z0-9]{0,2}", "-", false)), 100),
        noise in proptest::collection::vec(string_regex("[AGS019a -]{1,8}").unwrap(), 100),
    ) {
        let g = IdGrammar::default();
        let messages: Vec<String> = texts.into_iter().chain(noise).collect();
        check_agreement(&g, &ids, &messages);
    }

    #[test]
    fn grammar_agrees_with_git_log_grep_multi_character_separator(
        ids in proptest::collection::vec(id_strategy("[A-Z]{2}[0-9]{1,3}", "[A-Z][0-9]{0,2}", ".-", true), 260),
        texts in proptest::collection::vec(around(id_strategy("[A-Z]{2}[0-9]{1,2}", "[A-Z][0-9]{0,2}", ".-", true)), 100),
        noise in proptest::collection::vec(string_regex("[ABX19.x -]{1,9}").unwrap(), 100),
    ) {
        let g = grammar("[A-Z]{2}[0-9]+", "[A-Z][0-9]*", ".-", true).unwrap();
        let messages: Vec<String> = texts.into_iter().chain(noise).collect();
        check_agreement(&g, &ids, &messages);
    }

    #[test]
    fn grammar_agrees_with_git_log_grep_groups_and_bounds(
        ids in proptest::collection::vec(id_strategy("(AB|C)[0-9]{1,2}", "[XY][0-9]?", "::", false), 260),
        noise in proptest::collection::vec(string_regex("[ABCXY019: x]{1,9}").unwrap(), 140),
    ) {
        let g = grammar("(AB|C)[0-9]{1,2}", "[XY][0-9]?", "::", false).unwrap();
        check_agreement(&g, &ids, &noise);
    }
}

#[test]
fn charter_track_id_grammar() {
    let g = IdGrammar::default();
    assert_eq!(g.charter_track_id("DOC0").as_deref(), Some("DOC0"));
    assert_eq!(g.charter_track_id("DOC0-S1").as_deref(), Some("DOC0"));
    assert_eq!(g.charter_track_id("DOC0-S12").as_deref(), Some("DOC0"));
    assert!(g.is_charter_id("G0-S3"));
    // a work track, a track with a digit before the zero, a non-charter step, and text that is no ID
    assert!(!g.is_charter_id("DOC1-S1"));
    assert!(!g.is_charter_id("DOC10"));
    assert!(!g.is_charter_id("DOC0-E1"));
    assert!(!g.is_charter_id("0"));
    assert!(!g.is_charter_id("not an id"));
    // A control is a charter ID's sibling, never a charter ID.
    assert!(!g.is_charter_id("DOC0-C2"));
}

#[test]
fn control_id_is_a_charter_track_c_step() {
    let g = IdGrammar::default();
    assert!(g.is_control_id("DOC0-C2"));
    assert!(g.is_control_id("G0-C10"));
    // the charter track alone, its S and T steps, a work track, a digit before the zero, a C without a number,
    // and text that is no ID
    for id in [
        "DOC0",
        "DOC0-S1",
        "DOC0-T2",
        "DOC1-C2",
        "DOC10-C1",
        "DOC0-C",
        "DOC0-CX",
        "not an id",
    ] {
        assert!(!g.is_control_id(id), "{id}");
    }
}
