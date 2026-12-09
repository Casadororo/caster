//! The secret lint (§6.6).
//!
//! The secret samples are assembled at run time, so this file holds no literal that a secret scanner (the
//! repository's pre-commit hook, a forge's push protection) would take for a real credential.

use caster_contracts::ErrorCode;
use caster_contracts::flow::{PlannedSlice, ReviewPacket};
use caster_contracts::locale::Locale;
use caster_contracts::owner::{DecisionEntry, NewQuestion, StatusEntry};
use caster_contracts::proof::MutantRange;
use caster_contracts::review::{Decision, DecisionValue, Finding, Review};
use caster_formats::exam::{self, Placeholder};
use caster_formats::secrets::{self, SecretHit};
use caster_formats::{FormatError, decisions, plan, questions, queue, review, status};

/// One sample per pattern class, built at run time.
fn samples() -> Vec<(&'static str, String, String)> {
    let alnum = "aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW1xY".repeat(3);
    let key_header = format!("-----BEGIN {}PRIVATE KEY-----", "OPENSSH ");
    let key_footer = format!("-----END {}PRIVATE KEY-----", "OPENSSH ");
    let key_body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ";
    let basic = "dXNlcjpzM2NyM3RwYXNzd29yZA==";
    let mk = |class: &'static str, value: String, line: String| (class, value, line);
    vec![
        mk(
            secrets::PRIVATE_KEY,
            key_body.to_string(),
            format!("{key_header}\n{key_body}\n{key_footer}"),
        ),
        mk(secrets::GITHUB_TOKEN, format!("ghp_{}", &alnum[..36]), String::new()),
        mk(
            secrets::GITHUB_TOKEN,
            format!("github_{}_{}", "pat", &alnum[..40]),
            String::new(),
        ),
        mk(secrets::GITLAB_TOKEN, format!("glpat-{}", &alnum[..20]), String::new()),
        mk(
            secrets::AWS_ACCESS_KEY,
            format!("AKIA{}", "Q3J5X7Z9K2M4N6P8"),
            String::new(),
        ),
        mk(
            secrets::SLACK_TOKEN,
            format!("xoxb-{}", "1234567890-AbCdEfGhIj"),
            String::new(),
        ),
        mk(
            secrets::WEBHOOK_URL,
            format!("https://hooks.slack.com/{}/T000/B000/{}", "services", &alnum[..24]),
            String::new(),
        ),
        mk(
            secrets::API_KEY,
            format!("sk-{}-api03-{}", "ant", &alnum[..40]),
            String::new(),
        ),
        mk(
            secrets::API_KEY,
            format!("sk_{}_{}", "live", &alnum[..24]),
            String::new(),
        ),
        mk(secrets::API_KEY, format!("AIza{}", &alnum[..35]), String::new()),
        mk(secrets::REGISTRY_TOKEN, format!("npm_{}", &alnum[..36]), String::new()),
        mk(
            secrets::JWT,
            format!("eyJ{}.eyJ{}.{}", &alnum[..16], &alnum[1..20], &alnum[2..30]),
            String::new(),
        ),
        mk(
            secrets::BEARER_TOKEN,
            alnum[..32].to_string(),
            format!("Authorization: {} {}", "Bearer", &alnum[..32]),
        ),
        mk(
            secrets::BASIC_AUTH,
            basic.to_string(),
            format!("Authorization: {} {basic}", "Basic"),
        ),
        mk(
            secrets::URL_CREDENTIALS,
            "hunter2pass".to_string(),
            format!("git remote add o https://deploy:{}@example.com/r.git", "hunter2pass"),
        ),
        mk(
            secrets::HIGH_ENTROPY,
            "Zx81Qp0Lm2Rt7Vb4Nc6Kd9Wf3".to_string(),
            format!("api_key = \"{}\"", "Zx81Qp0Lm2Rt7Vb4Nc6Kd9Wf3"),
        ),
        mk(
            secrets::AUTH_HEADER,
            format!("tok{}", &alnum[..24]),
            format!("Authorization: tok{}", &alnum[..24]),
        ),
        mk(
            secrets::PASSWORD,
            "hunter22x".to_string(),
            format!("db_pass{} = {}", "word", "hunter22x"),
        ),
        mk(
            secrets::HIGH_ENTROPY,
            "q7W2e9R4t1Y6u3I8o5P0a7S2".to_string(),
            format!("the deploy token q7W2e9R4t1Y6u3I8o5P0a7S2 expires {}", "soon"),
        ),
    ]
}

/// The line a sample appears on: its own line, or the bare value.
fn sample_text(value: &str, line: &str) -> String {
    let body = if line.is_empty() { value } else { line };
    format!("A note before.\n{body}\nA note after.\n")
}

#[test]
fn secret_lint_every_class_is_found() {
    let mut seen: Vec<&str> = Vec::new();
    for (class, value, line) in samples() {
        let text = sample_text(&value, &line);
        let hits = secrets::scan(&text);
        assert!(hits.contains(&SecretHit::new(class, 2)), "{class}: {hits:?}");
        seen.push(class);
    }
    for class in secrets::CLASSES {
        assert!(seen.contains(class), "no sample for {class}");
    }
}

#[test]
fn secret_lint_messages_never_contain_the_value() {
    for (class, value, line) in samples() {
        let text = sample_text(&value, &line);
        let err = secrets::guard(&text).unwrap_err();
        assert_eq!(err.code, ErrorCode::SecretDetected);
        assert!(!err.message.contains(&value), "{class}: {}", err.message);
        assert!(err.message.contains("pattern"), "{}", err.message);
        let fe = secrets::check(&text).unwrap_err();
        assert!(matches!(fe, FormatError::Secret { .. }));
        assert!(!fe.to_string().contains(&value));
        assert!(!format!("{fe:?}").contains(&value));
        let as_json = serde_json::to_string(&secrets::scan(&text)).unwrap();
        assert!(!as_json.contains(&value), "{class}: {as_json}");
        let redacted = secrets::redact(&text);
        assert!(!redacted.contains(&value), "{class}: {redacted}");
        assert!(redacted.contains("[redacted: "), "{redacted}");
        assert!(redacted.starts_with("A note before.\n") && redacted.ends_with("A note after.\n"));
    }
}

#[test]
fn secret_lint_private_key_redacts_the_whole_block() {
    let text = format!(
        "x\n-----BEGIN {}PRIVATE KEY-----\nAAAA\nBBBB\n-----END {}PRIVATE KEY-----\ny\n",
        "RSA ", "RSA "
    );
    assert_eq!(secrets::redact(&text), "x\n[redacted: private key]\ny\n");
    let cut = format!("-----BEGIN {}PRIVATE KEY-----\nAAAA\n", "EC ");
    assert_eq!(
        secrets::redact(&cut),
        "[redacted: private key]",
        "a block with no footer runs to the end"
    );
}

#[test]
fn secret_lint_clean_text_passes() {
    // A word that ends in `sk` before a long kebab-case tail is not a key prefix (split so that a looser scanner
    // reading this file does not take it for one).
    let kebab = format!("{}{}", "risk-assess", "ment-for-the-new-feature-flag");
    for text in [
        "Run cargo test -p parser and report p95.",
        "The bearer token is read from the environment.",
        "Basic understanding of the parser is enough.",
        "review_key = \"{id|lower}\"",
        "key: src/formats/secret_patterns2.rs:42",
        "token: implementation detail",
        "password: $DEPLOY_PASSWORD",
        "https://user:${TOKEN}@example.com/repo.git",
        "Commit: 9c1e2d4",
        "tokens: 12345678901234567890",
        kebab.as_str(),
        "",
    ] {
        assert_eq!(secrets::scan(text), Vec::<SecretHit>::new(), "{text}");
        assert!(secrets::guard(text).is_ok());
        assert_eq!(secrets::redact(text), text);
    }
}

#[test]
fn secret_lint_writers_refuse_or_redact() {
    let secret = format!("ghp_{}", "aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW1xY12AB");
    let loc = Locale::default();

    // Fallible writers refuse.
    let qs = "## 1. Retry\n**Question:** How?\n**Answer:**\n";
    assert!(matches!(
        questions::answer(qs, 1, &format!("use {secret}"), &loc),
        Err(FormatError::Secret { class: "github token" })
    ));
    let mut s = PlannedSlice::default();
    s.id = "G1-S9".into();
    s.title = format!("rotate {secret}");
    assert!(matches!(plan::add("", &s), Err(FormatError::Secret { .. })));
    let mut r = Review::default();
    r.findings.push(Finding::default());
    r.findings[0].n = 1;
    assert!(matches!(
        review::decide(&mut r, 1, Decision::new(DecisionValue::Fix, secret.clone())),
        Err(FormatError::Secret { .. })
    ));
    assert_eq!(r.findings[0].decision, None);

    // Infallible writers redact; their checked twins refuse.
    let mut d = DecisionEntry::default();
    d.date = "2026-11-01".into();
    d.title = "Token".into();
    d.text = format!("store {secret}");
    assert!(!decisions::append("", &d).contains(&secret));
    assert!(decisions::append_checked("", &d).is_err());

    assert!(!queue::note("14:05", &secret).contains(&secret));
    assert!(queue::note_checked("14:05", &secret).is_err());

    let mut st = StatusEntry::default();
    st.date = "2026-11-01".into();
    st.id = "G1-S2".into();
    st.sha7 = "9c1e2d4".into();
    st.summary = format!("set {secret}");
    assert!(!status::line(&st).contains(&secret));
    assert!(status::line_checked(&st).is_err());

    let mut nq = NewQuestion::default();
    nq.title = "Token".into();
    nq.question = format!("Is {secret} still valid?");
    assert!(!questions::add("", &nq, &loc).0.contains(&secret));
    assert!(questions::add_checked("", &nq, &loc).is_err());

    let mut rv = Review::default();
    rv.id = "G1-S2".into();
    rv.confirmed = format!("found {secret}");
    let cfg = Default::default();
    assert!(!review::render_md(&rv, &cfg).contains(&secret));
    assert!(review::render_md_checked(&rv, &cfg).is_err());

    // The packet prompt carries claims, not secrets of its own.
    let p = ReviewPacket::default();
    assert!(secrets::scan(&review::packet_prompt(&p)).is_empty());
}

#[test]
fn secret_lint_one_hit_per_class_and_line() {
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL2mN4pQ6rS8tU0vW1xY12AB");
    let text = format!("{token} {token}\nnothing\n{token}");
    let hits = secrets::scan(&text);
    assert_eq!(
        hits,
        [
            SecretHit::new(secrets::GITHUB_TOKEN, 1),
            SecretHit::new(secrets::GITHUB_TOKEN, 3)
        ]
    );
}

/// The exam's parse is strict (docs/design/specialists.md §3.3): a key no struct knows is refused with its line at
/// every level, as is an item's argument grammar, every problem named at once; a skeleton with no scenes and no
/// threshold parses.
#[test]
fn exam_parse_refuses_unknown_key() {
    let ok = r#"[items."alpha.capture"]
kind = "producer"
tier = "baseline"
instrument = "tools/proof/capture.py"
args = "--scene {scene} --out {out}"
scenes = []
"#;
    let exam = exam::parse(ok).expect("a skeleton parses");
    assert_eq!(exam::settable(&exam.items["alpha.capture"]), ["scene"]);

    for (text, line) in [
        (format!("{ok}treshold = {{ m = {{ value = 1.0 }} }}\n"), 7),
        (format!("{ok}\n[classes.core]\nrequired = []\noptional = []\n"), 10),
        (format!("{ok}\n[regression]\nbudget = 3\n"), 9),
        ("[items.\"a.b\"]\nthreshold = { m = { valeu = 1.0 } }\n".to_string(), 2),
    ] {
        match exam::parse(&text) {
            Err(FormatError::Syntax { line: l, message }) => {
                assert_eq!(l, line, "{text}: {message}");
                assert!(message.contains("unknown field"), "{message}");
            }
            other => panic!("{text}: {other:?}"),
        }
    }

    let bad = r#"[items."alpha.x"]
args = "--in {input:1} --of {from} --at {where} {scene"
inputs = ["a.toml"]
label = "two\nlines"
scenes = ["-x", "Wide", "ok-1"]

[regression]
args = { seed = ["1"], scene = ["--all"] }
"#;
    let Err(FormatError::Invalid(msg)) = exam::parse(bad) else {
        panic!("{bad} parsed");
    };
    for want in [
        r#"items."alpha.x".args: {where} is no placeholder"#,
        r#"items."alpha.x".label"#,
        r#"items."alpha.x".scenes: "-x""#,
        r#"items."alpha.x".scenes: "Wide""#,
        "regression.args.seed: not a placeholder",
        r#"regression.args.scene: "--all""#,
    ] {
        assert!(msg.contains(want), "{want} in {msg}");
    }
    assert!(!msg.contains("ok-1"), "{msg}");
    let missing = "[items.\"alpha.x\"]\nargs = \"--in {input:1} --of {from}\"\ninputs = [\"a.toml\"]\n";
    let Err(FormatError::Invalid(msg)) = exam::parse(missing) else {
        panic!("{missing} parsed");
    };
    assert!(msg.contains("{input:1} names no input (the item has 1)"), "{msg}");
    assert!(msg.contains("{from} needs the item's `from`"), "{msg}");
}

/// Mutant specs (`proof/mutants.toml`, specialists §3.3) parse as strictly as the exam: an unknown key is an error
/// with its line, and each spec needs an item, an operator name, a plain golden path and ordered finite ranges; an
/// integer range stays integers, a range with a non-integer end reads as numbers.
#[test]
fn mutants_parse_is_strict() {
    let ok = concat!(
        "[[mutant]]\nitem = \"alpha.outline\"\nop = \"line_erode\"\n",
        "params = { px = [1, 3], blur = [0.5, 2] }\ngolden = \"golden/g2.png\"\n",
    );
    let m = exam::parse_mutants(ok).expect("a spec parses");
    assert_eq!(m.mutant.len(), 1);
    assert_eq!(m.mutant[0].params["px"], MutantRange::Int([1, 3]));
    assert_eq!(m.mutant[0].params["blur"], MutantRange::Float([0.5, 2.0]));
    assert!(exam::parse_mutants("").unwrap().mutant.is_empty());
    for (text, line) in [
        (format!("{ok}seed = 3\n"), 6),
        ("[[mutant]]\nitem = \"a.b\"\nparams = { px = [1] }\n".to_string(), 3),
        ("[mutant]\nitem = \"a.b\"\n".to_string(), 1),
    ] {
        match exam::parse_mutants(&text) {
            Err(FormatError::Syntax { line: l, message }) => assert_eq!(l, line, "{text}: {message}"),
            other => panic!("{text}: {other:?}"),
        }
    }
    let bad = "[[mutant]]\nop = \"Erode!\"\nparams = { Px = [3, 1], f = [2.0, 1.5] }\ngolden = \"../canon/x.md\"\n";
    let Err(FormatError::Invalid(msg)) = exam::parse_mutants(bad) else {
        panic!("{bad} parsed");
    };
    for want in [
        "mutant 1: `item` names no exam item",
        "`op` is not an operator name",
        "`golden` is not a plain relative path",
        "parameter \"Px\" is not a name",
        "parameter Px is not a finite range",
        "parameter f is not a finite range",
    ] {
        assert!(msg.contains(want), "{want} in {msg}");
    }
}

/// The debt over existing work (`proof/debt.toml`, specialists §6.2) parses as strictly as the exam, and what
/// `render_debt` writes reads back as it was: an unknown key is an error with its line; `measured` is a full SHA, each
/// entry names an item, plain arguments, a finite value and plain relative failing paths.
#[test]
fn debt_parse_is_strict_and_renders_back() {
    let sha = "a".repeat(40);
    let ok = format!(
        "measured = \"{sha}\"\nstep = \"20260101-0001-proof-debt_alpha\"\n\n[[debt]]\nitem = \"alpha.check\"\n\
         value = 2.0\nfailing = [\"src/a.txt\"]\n\n[[debt]]\nitem = \"alpha.size\"\nargs = {{ scene = \"night\" }}\n"
    );
    let d = exam::parse_debt(&ok).expect("a debt parses");
    assert_eq!(d.measured, sha);
    assert_eq!(d.debt.len(), 2);
    assert_eq!(
        (d.debt[0].value, d.debt[0].failing.as_slice()),
        (Some(2.0), &["src/a.txt".to_string()][..])
    );
    assert_eq!(d.debt[1].args["scene"], "night");
    assert_eq!(exam::parse_debt(&exam::render_debt(&d).unwrap()).unwrap(), d);
    assert!(exam::parse_debt("").unwrap().debt.is_empty());
    match exam::parse_debt(&format!("{ok}extra = 1\n")) {
        Err(FormatError::Syntax { line, .. }) => assert_eq!(line, 12),
        other => panic!("{other:?}"),
    }
    let bad = "measured = \"abc\"\n\n[[debt]]\nitem = \" \"\nargs = { scene = \"../x\" }\nvalue = nan\n\
               failing = [\"../x.txt\"]\n";
    let Err(FormatError::Invalid(msg)) = exam::parse_debt(bad) else {
        panic!("{bad} parsed");
    };
    for want in [
        "`measured` is not a full commit SHA",
        "debt 1: `item` names no exam item",
        "an argument is not one plain value",
        "`value` is not a finite number",
        "a `failing` path is not a plain relative path",
    ] {
        assert!(msg.contains(want), "{want} in {msg}");
    }
}

/// The goldens' environment (`proof/env.toml`, specialists §6.5) parses strictly, and what `render_env` writes reads
/// back as it was, a multi-line command output included: `measured` is a full SHA, each golden `golden/<name>`.
#[test]
fn golden_env_parse_is_strict_and_renders_back() {
    let sha = "b".repeat(40);
    let ok = r#"measured = "SHA"
step = "20260101-0001-proof-remeasure"
golden = ["golden/alpha.shot"]

[fingerprint]
os = "linux 6.1 x86_64"

[[fingerprint.commands]]
command = "tool --version"
output = "tool 1.2\nbuilt today"
"#
    .replace("SHA", &sha);
    let e = exam::parse_env(&ok).expect("a record parses");
    assert_eq!(
        (e.measured.as_str(), e.golden.as_slice()),
        (sha.as_str(), &["golden/alpha.shot".to_string()][..])
    );
    assert_eq!(e.fingerprint.commands[0].output, "tool 1.2\nbuilt today");
    assert_eq!(exam::parse_env(&exam::render_env(&e).unwrap()).unwrap(), e);
    // An unknown key is refused where it stands, as in the top-level table.
    let extra = ok.replace("step =", "extra = 1\nstep =");
    assert!(matches!(exam::parse_env(&extra), Err(FormatError::Syntax { .. })));
    let bad = r#"measured = "abc"
golden = ["golden/a/b", "shot", "golden/.."]
"#;
    let Err(FormatError::Invalid(msg)) = exam::parse_env(bad) else {
        panic!("{bad} parsed");
    };
    for want in [
        "`measured` is not a full commit SHA",
        "\"golden/a/b\" is not golden/<name>",
        "\"shot\" is not golden/<name>",
        "\"golden/..\" is not golden/<name>",
    ] {
        assert!(msg.contains(want), "{want} in {msg}");
    }
}

/// The argument grammar (§7.3 step 5, BR011): a value is `[a-z0-9][a-z0-9._=-]*`, so none reads as an option, a
/// path or a quoted word; the placeholders are exactly `{scene}`, `{out}`, `{from}`, `{input:N}` and `{seed}`, and
/// only `{scene}` is settable.
#[test]
fn exam_arg_value_refuses_leading_dash() {
    for v in [
        "-x", "--all", "-", "", "A", "a b", "a/b", r"..\x", "\"a\"", "a;b", "é", "_a", ".a", "=a",
    ] {
        assert!(!exam::arg_value_ok(v), "{v:?}");
    }
    for v in ["a", "0", "part1", "wide-1", "a.b_c=d-e", "9x"] {
        assert!(exam::arg_value_ok(v), "{v:?}");
    }
    assert_eq!(
        exam::placeholders("--a {scene} x{out}/y {from}/s.png {input:0} {input:12} --seed={seed}"),
        Ok(vec![
            Placeholder::Scene,
            Placeholder::Out,
            Placeholder::From,
            Placeholder::Input(0),
            Placeholder::Input(12),
            Placeholder::Seed
        ])
    );
    for bad in [
        "{scene",
        "scene}",
        "}{",
        "{{scene}}",
        "{input:}",
        "{input:-1}",
        "{input:x}",
        "{Scene}",
        "{ out }",
    ] {
        assert!(exam::placeholders(bad).is_err(), "{bad}");
    }
    assert_eq!(exam::placeholders("--check tests"), Ok(vec![]));
    assert_eq!(Placeholder::Scene.key(), Some("scene"));
    assert_eq!(Placeholder::Seed.key(), None);
}

/// A class's required items, as the contract block and BR010 read them (specialists §3.3): the class's order, a
/// repeat once; nothing at all for a class the exam lacks, or one naming an item the exam does not define or names
/// outside `<specialist>.<name>`. Item names are those of EX002.
#[test]
fn exam_required_items_of_a_class() {
    let text = "[items.\"alpha.b\"]\n[items.\"alpha.a\"]\n[items.\"beta.c\"]\n[items.\"alpha.Up\"]\n\
                [classes.ok]\nrequired = [\"alpha.b\", \"alpha.a\", \"alpha.b\"]\n\
                [classes.none]\nrequired = []\n\
                [classes.undefined]\nrequired = [\"alpha.a\", \"alpha.z\"]\n\
                [classes.foreign]\nrequired = [\"alpha.a\", \"beta.c\"]\n\
                [classes.cased]\nrequired = [\"alpha.Up\"]\n";
    let e = exam::parse(text).expect("parses");
    let names = |class: &str| exam::required(&e, "alpha", class).map(|v| v.iter().map(|(n, _)| *n).collect::<Vec<_>>());
    assert_eq!(names("ok"), Some(vec!["alpha.b", "alpha.a"]));
    assert_eq!(names("none"), Some(vec![]));
    for class in ["absent", "undefined", "foreign", "cased"] {
        assert_eq!(names(class), None, "{class}");
    }
    for (name, specialist) in [("alpha.a", "alpha"), ("alpha.0-x_y", "alpha"), ("a-1.b", "a-1")] {
        assert!(exam::is_item_name(name, specialist), "{name}");
        assert_eq!(exam::item_specialist(name), Some(specialist), "{name}");
    }
    for name in [
        "alpha",
        "alpha.",
        ".a",
        "alpha.a.b",
        "alpha._a",
        "Alpha.a",
        "1lpha.a",
        "alpha.a b",
        "-alpha.a",
    ] {
        assert_eq!(exam::item_specialist(name), None, "{name}");
    }
    assert!(!exam::is_item_name("alpha.a", "alp"));
    assert!(!exam::is_item_name("alpha.a", ""));
}

/// The one check of a value from outside the exam (BR011 and the proof runner): a key the item's `args` lets a value
/// set, a value of the grammar, a scene of the item's.
#[test]
fn exam_value_problem_is_the_runners_check() {
    let e = exam::parse(
        "[items.\"alpha.x\"]\nargs = \"--scene {scene} --out {out} --seed {seed}\"\nscenes = [\"wide\", \"close-1\"]\n",
    )
    .expect("parses");
    let item = &e.items["alpha.x"];
    assert_eq!(exam::value_problem(item, "scene", "wide"), None);
    assert_eq!(exam::value_problem(item, "scene", "close-1"), None);
    for (key, value, why) in [
        ("out", "x", "it has no {out} a value may set"),
        ("seed", "1", "it has no {seed} a value may set"),
        ("Scene", "wide", "it has no {Scene} a value may set"),
        ("scene", "-wide", "scene \"-wide\" is not a value"),
        ("scene", "tall", "scene tall is not one of its scenes (wide, close-1)"),
    ] {
        let got = exam::value_problem(item, key, value).unwrap_or_default();
        assert!(got.contains(why), "{key}={value}: {got}");
    }
}
