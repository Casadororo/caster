//! The executor guard's table (`fixtures/policy/guard.toml`): neutral verdicts for tool calls and argv.

mod common;

use caster_policy::{GUARD_REASON, GuardCall, GuardInput, GuardSpec, Verdict, guard_check, guard_check_with};
use common::{LEAK_TERMS, fixture, root, runs_here};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    argv: Option<Vec<String>>,
    tool: Option<String>,
    input: Option<toml::Value>,
    cwd: Option<String>,
    os: Option<String>,
    expect: String,
    kind: Option<String>,
    #[allow(dead_code)]
    note: Option<String>,
}

fn spec() -> GuardSpec {
    fixture("guard.toml")["guard"].clone().try_into().expect("guard spec")
}

/// A guard verdict names no rule ID, no rule text and no tool of the primary's world.
fn assert_neutral(v: &Verdict) {
    if let Verdict::Deny { rule, reason, hint } = v {
        assert_eq!(reason, GUARD_REASON);
        for t in [*rule, reason.as_str(), hint.as_deref().unwrap_or_default()] {
            let lower = t.to_lowercase();
            assert!(!lower.contains("r-"), "a rule ID in `{t}`");
            assert!(!lower.contains("caster"), "a tool name in `{t}`");
            for term in LEAK_TERMS {
                assert!(!lower.contains(term), "`{term}` in `{t}`");
            }
        }
    }
    assert!(!matches!(v, Verdict::Ask { .. }), "the guard never asks");
}

#[test]
fn guard_policy_cases() {
    let g = spec();
    let table = fixture("guard.toml");
    let cases: Vec<Case> = table["case"].clone().try_into().expect("cases");
    let clone = format!("{}/exec/clone", root());
    let (mut denies, mut allows) = (0, 0);
    let mut failures = Vec::new();
    for (n, case) in cases.iter().enumerate() {
        match case.expect.as_str() {
            "deny" => denies += 1,
            "allow" => allows += 1,
            other => panic!("case {n}: unknown expect {other}"),
        }
        if !runs_here(case.os.as_deref()) {
            continue;
        }
        let call = match (&case.argv, &case.tool) {
            (Some(argv), None) => GuardCall::Argv { argv: argv.clone() },
            (None, Some(name)) => GuardCall::Tool {
                name: name.clone(),
                input: serde_json::to_value(case.input.clone().unwrap_or(toml::Value::Table(Default::default())))
                    .expect("json"),
            },
            _ => panic!("case {n}: give exactly one of argv and tool"),
        };
        let input = GuardInput::new(case.cwd.clone().unwrap_or_else(|| clone.clone()), call);
        let verdict = guard_check(&g, &input);
        assert_neutral(&verdict);
        let ok = match (case.expect.as_str(), &verdict) {
            ("allow", Verdict::Allow) => true,
            ("deny", Verdict::Deny { rule, .. }) => case.kind.as_deref().is_none_or(|k| k == *rule),
            _ => false,
        };
        if !ok {
            failures.push(format!(
                "  case {n} {:?}: expected {} {:?}, got {verdict:?}",
                input.call, case.expect, case.kind
            ));
        }
    }
    assert!(failures.is_empty(), "guard.toml:\n{}", failures.join("\n"));
    assert!(denies >= 3 && allows >= 3);
}

/// A link inside the clone that points out of it is followed when the caller canonicalises.
#[test]
fn guard_follows_links_out_of_the_clone() {
    let g = spec();
    let clone = PathBuf::from(format!("{}/exec/clone", root()));
    let link = clone.join("vendor");
    let outside = PathBuf::from(format!("{}/elsewhere", root()));
    let key = |x: &Path| x.to_string_lossy().replace('\\', "/").to_lowercase();
    let canon = move |p: &Path| -> Option<PathBuf> { (key(p) == key(&link)).then(|| outside.clone()) };
    let call = GuardCall::Tool {
        name: "write_file".into(),
        input: serde_json::json!({ "path": "vendor/x.txt" }),
    };
    let input = GuardInput::new(clone.clone(), call);
    assert_eq!(guard_check(&g, &input), Verdict::Allow);
    match guard_check_with(&g, &input, &canon) {
        Verdict::Deny { rule, .. } => assert_eq!(rule, "path"),
        other => panic!("{other:?}"),
    }
}

/// A default spec has no clone, so every path is outside it.
#[test]
fn guard_default_spec_denies_paths() {
    let g = GuardSpec::default();
    let input = GuardInput::new(
        root(),
        GuardCall::Tool {
            name: "read_file".into(),
            input: serde_json::json!({ "path": "/etc/hosts" }),
        },
    );
    assert!(guard_check(&g, &input).is_deny());
}
