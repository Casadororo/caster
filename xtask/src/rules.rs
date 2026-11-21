//! `xtask rules`: checks `methodology/rules.toml` against the tests, the chapters and the policy engine, and
//! regenerates the rule table of `methodology/14-safety.md` (architecture §15).
//!
//! | Rule | What it checks |
//! |---|---|
//! | RUL001 | every test glob of an enforced rule matches at least one test of the workspace |
//! | RUL002 | every rule ID a methodology chapter cites exists |
//! | RUL003 | every rule ID the policy engine names (sources and `fixtures/policy/` file names) exists |
//! | RUL004 | rule IDs are unique |
//! | RUL005 | the generated table of chapter 14 is current (with `--check`) |
//!
//! The test names come from `cargo test --workspace --exclude xtask --features <canary features> -- --list`, plus
//! a source scan of xtask's own tests (architecture §17:
//! the credential tests exist only with the `canary-endpoint` features), from a file (`--tests-from`, one name
//! or one `cargo test -- --list` line per line), or from a source scan (`--scan`, `#[test]` functions).
//!
//! The desktop app's tests are never in the workspace's listing (docs/design/app.md §6.2): its crate is a cargo
//! workspace of its own and its frontend tests run under vitest. Both listings add them by a source scan: the
//! `#[test]` functions of `crates/caster-app` and the `it(…)`/`test(…)` names of `app/test/`.

use crate::util::{
    Finding, cargo, code_lines, fail, files_with_ext, output, read_optional, rel, replace_block, report,
    root_or_default,
};
use anyhow::{Context, Result};
use caster_contracts::rules::{Rule, RulesFile, Strength};
use regex::Regex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The rules file, relative to the root.
pub const RULES_TOML: &str = "methodology/rules.toml";
/// The chapter holding the generated table.
pub const SAFETY_CHAPTER: &str = "methodology/14-safety.md";
/// The markers around the generated table.
pub const TABLE_BEGIN: &str = "<!-- >>> caster rules-table -->";
pub const TABLE_END: &str = "<!-- <<< caster rules-table -->";
/// The features that turn the credential tests on (architecture §17).
pub const CANARY_FEATURES: &str = "caster-claude/canary-endpoint,caster-exec/canary-endpoint";

#[derive(Debug, Clone, Default, clap::Args)]
pub struct RulesArgs {
    /// Write nothing; fail when the table of chapter 14 is not current.
    #[arg(long)]
    pub check: bool,
    /// Read the test names from this file instead of listing them with cargo.
    #[arg(long, value_name = "FILE", conflicts_with = "scan")]
    pub tests_from: Option<PathBuf>,
    /// Collect the test names by scanning the sources for #[test] functions instead of listing them with cargo.
    #[arg(long)]
    pub scan: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// Test function names from `cargo test -- --list` output or a plain list: the last path segment of each
/// `<path>: test` line, or each bare name.
pub fn parse_test_list(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = match line.strip_suffix(": test") {
            Some(path) => {
                // Doctests (`src/lib.rs - item (line 3)`) are not test functions.
                if path.contains(" - ") {
                    continue;
                }
                path
            }
            None if line.ends_with(": benchmark") || line.contains(' ') => continue,
            None => line,
        };
        out.insert(name.rsplit("::").next().unwrap_or(name).to_string());
    }
    out
}

/// Test function names from a source scan: every `fn` that follows a `#[test]` attribute (possibly after other
/// attributes), in every member's `src`, `tests` and `benches`.
pub fn scan_tests(root: &Path) -> Result<BTreeSet<String>> {
    let mut names = scan_members(root, &|_| true)?;
    names.extend(scan_frontend_tests(root)?);
    Ok(names)
}

/// The desktop app's frontend tests, relative to the root.
pub const APP_TESTS: &str = "app/test";

/// The names of the frontend tests: the first argument of every `it(…)` and `test(…)` in `app/test/**/*.ts(x)`,
/// outside `//` comment lines.
pub fn scan_frontend_tests(root: &Path) -> Result<BTreeSet<String>> {
    let call = Regex::new(r#"\b(?:it|test)(?:\.\w+)?\(\s*(['"`])([^'"`]+)['"`]"#).expect("test call regex");
    let mut out = BTreeSet::new();
    let dir = root.join(APP_TESTS);
    if !dir.is_dir() {
        return Ok(out);
    }
    for path in files_with_ext(&dir, "ts")
        .into_iter()
        .chain(files_with_ext(&dir, "tsx"))
    {
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let code: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        out.extend(call.captures_iter(&code.join("\n")).map(|c| c[2].to_string()));
    }
    Ok(out)
}

/// [`scan_tests`] over the members whose package name `keep` accepts.
fn scan_members(root: &Path, keep: &dyn Fn(&str) -> bool) -> Result<BTreeSet<String>> {
    let fn_re =
        Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)").expect("fn regex");
    let mut out = BTreeSet::new();
    for m in crate::workspace::members(root)?.into_iter().filter(|m| keep(&m.name)) {
        for path in m.rust_files(&["src", "tests", "benches"]) {
            let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
            let mut pending = false;
            for line in code_lines(&text) {
                let t = line.trim();
                let rest = match t.strip_prefix("#[test]") {
                    Some(rest) => {
                        pending = true;
                        rest
                    }
                    None => line.as_str(),
                };
                if pending {
                    if let Some(c) = fn_re.captures(rest) {
                        out.insert(c[1].to_string());
                        pending = false;
                    } else if !(rest.trim().is_empty() || rest.trim().starts_with("#[")) {
                        pending = false;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The workspace's test names as cargo lists them, with the canary features on.
///
/// xtask itself is left out of the listing and scanned instead: building its test targets under the workspace's
/// unified features would rebuild the xtask binary that is running this check, which Windows refuses to replace.
pub fn cargo_tests(root: &Path) -> Result<BTreeSet<String>> {
    let mut cmd = cargo();
    cmd.current_dir(root).args([
        "test",
        "--workspace",
        "--exclude",
        "xtask",
        "--locked",
        "--features",
        CANARY_FEATURES,
        "--",
        "--list",
        "--format",
        "terse",
    ]);
    let out = output(&mut cmd, "cargo test --workspace --exclude xtask -- --list")?;
    let mut names = parse_test_list(&out);
    names.extend(scan_members(root, &|name| {
        name == "xtask" || name == crate::capabilities::APP_CRATE
    })?);
    names.extend(scan_frontend_tests(root)?);
    Ok(names)
}

fn is_enforced(rule: &Rule) -> bool {
    rule.enforced_by.iter().any(|e| e != "discipline")
}

/// RUL001: each test glob of an enforced rule matches a test.
pub fn test_findings(rules: &RulesFile, tests: &BTreeSet<String>) -> Vec<Finding> {
    let mut f = Vec::new();
    for rule in &rules.rule {
        if !is_enforced(rule) {
            continue;
        }
        if rule.tests.is_empty() {
            f.push(Finding::file(
                RULES_TOML,
                "RUL001",
                format!("{} is enforced but names no test", rule.id),
            ));
        }
        for glob in &rule.tests {
            let mut one = Rule::default();
            one.tests = vec![glob.clone()];
            if !tests.iter().any(|t| one.matches_test(t)) {
                f.push(Finding::file(
                    RULES_TOML,
                    "RUL001",
                    format!("{}: no test matches {glob:?}", rule.id),
                ));
            }
        }
    }
    f
}

/// Whether `id` names a rule of the file; an ID ending in `*` in the file covers every ID with its prefix.
fn known(rules: &RulesFile, id: &str) -> bool {
    rules.rule.iter().any(|r| match r.id.strip_suffix('*') {
        Some(prefix) => id.starts_with(prefix),
        None => r.id == id,
    })
}

fn rule_id_regex() -> Regex {
    Regex::new(r"\bR-[A-Z]+-(?:[0-9]+|\*)").expect("rule id regex")
}

/// RUL002: rule IDs cited by the methodology chapters.
pub fn chapter_findings(root: &Path, rules: &RulesFile) -> Result<Vec<Finding>> {
    let re = rule_id_regex();
    let mut f = Vec::new();
    for path in files_with_ext(&root.join("methodology"), "md") {
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        for (n, line) in text.lines().enumerate() {
            for m in re.find_iter(line) {
                if !known(rules, m.as_str()) {
                    f.push(Finding::new(
                        rel(root, &path),
                        n + 1,
                        "RUL002",
                        format!("cites {}, which rules.toml does not define", m.as_str()),
                    ));
                }
            }
        }
    }
    Ok(f)
}

/// RUL003: rule IDs named by the policy engine: string literals in caster-policy's sources, and the rule files of
/// `fixtures/policy/` (`r_git_01.toml` → `R-GIT-01`).
pub fn policy_findings(root: &Path, rules: &RulesFile) -> Result<Vec<Finding>> {
    let lit = Regex::new(r#""(R-[A-Z]+-[0-9]+)""#).expect("policy id regex");
    let mut f = Vec::new();
    for path in files_with_ext(&root.join("crates/caster-policy/src"), "rs") {
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        for (n, line) in code_lines(&text).iter().enumerate() {
            for c in lit.captures_iter(line) {
                if !known(rules, &c[1]) {
                    f.push(Finding::new(
                        rel(root, &path),
                        n + 1,
                        "RUL003",
                        format!("the policy engine names {}, which rules.toml does not define", &c[1]),
                    ));
                }
            }
        }
    }
    let stem_re = Regex::new(r"^r[_-]([a-z]+)[_-]([0-9]+)$").expect("policy file regex");
    let dir = root.join("fixtures/policy");
    if dir.is_dir() {
        let mut files: Vec<PathBuf> = walkdir::WalkDir::new(&dir)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        files.sort();
        for path in files {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if let Some(c) = stem_re.captures(&stem) {
                let id = format!("R-{}-{}", c[1].to_uppercase(), &c[2]);
                if !known(rules, &id) {
                    f.push(Finding::file(
                        rel(root, &path),
                        "RUL003",
                        format!("a policy table for {id}, which rules.toml does not define"),
                    ));
                }
            }
        }
    }
    Ok(f)
}

/// RUL004: unique IDs.
pub fn duplicate_findings(rules: &RulesFile) -> Vec<Finding> {
    let mut seen = BTreeSet::new();
    rules
        .rule
        .iter()
        .filter(|r| !seen.insert(r.id.clone()))
        .map(|r| Finding::file(RULES_TOML, "RUL004", format!("{} is defined twice", r.id)))
        .collect()
}

fn strength_name(s: Strength) -> &'static str {
    match s {
        Strength::Hard => "hard",
        Strength::Soft => "soft",
        _ => "discipline",
    }
}

/// The table of chapter 14: one row per rule, in file order.
pub fn render_table(rules: &RulesFile) -> String {
    let mut out = String::from("| ID | Strength | Rule |\n|---|---|---|\n");
    for r in &rules.rule {
        let text = r.text.trim().replace('\n', " ").replace('|', "\\|");
        out.push_str(&format!("| {} | {} | {} |\n", r.id, strength_name(r.strength), text));
    }
    out
}

/// The chapter with its table regenerated; `Ok(None)` when the chapter does not exist yet.
fn regenerated_chapter(root: &Path, rules: &RulesFile) -> Result<Option<(String, String)>> {
    let Some(doc) = read_optional(&root.join(SAFETY_CHAPTER))? else {
        return Ok(None);
    };
    let new = replace_block(&doc, TABLE_BEGIN, TABLE_END, &render_table(rules))
        .with_context(|| format!("{SAFETY_CHAPTER} has no {TABLE_BEGIN} … {TABLE_END} block"))?;
    Ok(Some((doc, new)))
}

/// Every finding but the test ones (which need the test list).
pub fn static_findings(root: &Path, rules: &RulesFile) -> Result<Vec<Finding>> {
    let mut f = duplicate_findings(rules);
    f.extend(chapter_findings(root, rules)?);
    f.extend(policy_findings(root, rules)?);
    Ok(f)
}

pub fn load(root: &Path) -> Result<RulesFile> {
    let path = root.join(RULES_TOML);
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    RulesFile::parse(&text).with_context(|| format!("cannot parse {RULES_TOML}"))
}

/// Runs the whole check; with `check`, the table is compared instead of written.
pub fn run_at(root: &Path, args: &RulesArgs) -> Result<Vec<Finding>> {
    let rules = load(root)?;
    let mut f = static_findings(root, &rules)?;
    match regenerated_chapter(root, &rules) {
        Ok(None) => println!("rules: {SAFETY_CHAPTER} is not present; table skipped"),
        Ok(Some((old, new))) if old != new => {
            if args.check {
                f.push(Finding::file(
                    SAFETY_CHAPTER,
                    "RUL005",
                    "the rule table is stale; run `cargo xtask rules`",
                ));
            } else {
                std::fs::write(root.join(SAFETY_CHAPTER), new)
                    .with_context(|| format!("cannot write {SAFETY_CHAPTER}"))?;
                println!("rules: {SAFETY_CHAPTER} table regenerated");
            }
        }
        Ok(Some(_)) => {}
        Err(e) => f.push(Finding::file(SAFETY_CHAPTER, "RUL005", format!("{e:#}"))),
    }
    let tests = match (&args.tests_from, args.scan) {
        (Some(file), _) => {
            parse_test_list(&std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?)
        }
        (None, true) => scan_tests(root)?,
        (None, false) => cargo_tests(root)?,
    };
    f.extend(test_findings(&rules, &tests));
    Ok(f)
}

pub fn run(args: &RulesArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match run_at(&root, args) {
        Ok(f) => report(if args.check { "rules --check" } else { "rules" }, f, RULES_TOML),
        Err(e) => fail("rules", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = r#"
[[rule]]
id = "R-ONE-01"
text = "First | rule."
strength = "hard"
enforced_by = ["xtask:capabilities"]
tests = ["one_exact", "one_prefix_*"]

[[rule]]
id = "R-TWO-01"
text = "Second rule."
strength = "soft"
enforced_by = ["discipline"]

[[rule]]
id = "R-PROJ-*"
text = "Project rules."
strength = "soft"
enforced_by = ["hook:pre-tool-use"]
tests = ["proj_rule"]
"#;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("methodology")).unwrap();
        std::fs::write(root.join(RULES_TOML), RULES).unwrap();
        std::fs::write(
            root.join(SAFETY_CHAPTER),
            format!("# 14\n\nIntro cites R-ONE-01.\n\n{TABLE_BEGIN}\nold\n{TABLE_END}\n\nEnd.\n"),
        )
        .unwrap();
        std::fs::write(
            root.join("methodology/05-lanes.md"),
            "R-TWO-01 and R-PROJ-07, but R-SIX-02.\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("crates/caster-policy/src")).unwrap();
        std::fs::write(
            root.join("crates/caster-policy/src/lib.rs"),
            "const A: &str = \"R-ONE-01\";\n// \"R-NOPE-01\" in a comment\nconst B: &str = \"R-GHOST-03\";\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("fixtures/policy")).unwrap();
        std::fs::write(root.join("fixtures/policy/r_one_01.toml"), "").unwrap();
        std::fs::write(root.join("fixtures/policy/r_lost_02.toml"), "").unwrap();
        dir
    }

    #[test]
    fn rules_parse_test_list_takes_function_names() {
        let list = "caster_io::gitx::tests::git_push_uses_explicit_refspec: test\n\
                    plain_name\n\
                    src/lib.rs - Foo (line 3): test\n\
                    bench_x: benchmark\n\
                    \n\
                    12 tests, 0 benchmarks\n";
        let names = parse_test_list(list);
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            vec!["git_push_uses_explicit_refspec".to_string(), "plain_name".to_string()]
        );
    }

    #[test]
    fn rules_check_tests_chapters_and_policy_ids() {
        let dir = fixture();
        let root = dir.path();
        let rules = load(root).unwrap();
        let tests: BTreeSet<String> = ["one_exact", "one_prefix_case_a"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t = test_findings(&rules, &tests);
        assert_eq!(t.len(), 1, "{t:?}");
        assert!(t[0].message.contains("R-PROJ-*: no test matches \"proj_rule\""));

        let s = static_findings(root, &rules).unwrap();
        let shown: Vec<String> = s.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            vec![
                "methodology/05-lanes.md:1: [RUL002] cites R-SIX-02, which rules.toml does not define",
                "crates/caster-policy/src/lib.rs:3: [RUL003] the policy engine names R-GHOST-03, which rules.toml does not define",
                "fixtures/policy/r_lost_02.toml: [RUL003] a policy table for R-LOST-02, which rules.toml does not define",
            ],
        );
    }

    #[test]
    fn rules_regenerate_the_safety_table() {
        let dir = fixture();
        let root = dir.path();
        let args = RulesArgs {
            check: true,
            tests_from: Some(root.join("tests.txt")),
            ..RulesArgs::default()
        };
        std::fs::write(root.join("tests.txt"), "one_exact\none_prefix_a\nproj_rule\n").unwrap();
        let f = run_at(root, &args).unwrap();
        assert!(f.iter().any(|x| x.rule == "RUL005"), "{f:?}");
        let write = RulesArgs {
            check: false,
            ..args.clone()
        };
        let f = run_at(root, &write).unwrap();
        assert!(f.iter().all(|x| x.rule != "RUL005" && x.rule != "RUL001"), "{f:?}");
        let doc = std::fs::read_to_string(root.join(SAFETY_CHAPTER)).unwrap();
        assert!(doc.contains(&format!(
            "{TABLE_BEGIN}\n| ID | Strength | Rule |\n|---|---|---|\n| R-ONE-01 | hard | First \\| rule. |\n\
             | R-TWO-01 | soft | Second rule. |\n| R-PROJ-* | soft | Project rules. |\n{TABLE_END}\n\nEnd.\n"
        )));
        assert!(run_at(root, &args).unwrap().iter().all(|x| x.rule != "RUL005"));
    }

    #[test]
    fn rules_scan_finds_the_app_tests() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("crates/caster-app");
        std::fs::create_dir_all(app.join("tests")).unwrap();
        std::fs::write(
            app.join("Cargo.toml"),
            "[package]\nname = \"caster-app\"\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(app.join("tests/security.rs"), "#[test]\nfn app_csp_is_strict() {}\n").unwrap();
        std::fs::create_dir_all(dir.path().join("app/test")).unwrap();
        std::fs::write(
            dir.path().join("app/test/security.test.ts"),
            "describe('x', () => {\n  it('app_no_inline_style_attributes', () => {});\n  \
             test(\"renders\", () => {});\n  it.skip(`later`, () => {});\n});\n// it('commented out')\n",
        )
        .unwrap();
        let front: Vec<String> = scan_frontend_tests(dir.path()).unwrap().into_iter().collect();
        assert_eq!(front, ["app_no_inline_style_attributes", "later", "renders"]);
        let all = scan_tests(dir.path()).unwrap();
        assert!(all.contains("app_csp_is_strict") && all.contains("app_no_inline_style_attributes"));
        // This repository's app tests are found, though cargo's workspace listing never sees them.
        let ws = scan_tests(&crate::util::workspace_root()).unwrap();
        for name in [
            "app_capability_grants_only_app_commands",
            "app_read_ops_do_not_mark_dirty",
            "app_no_inline_style_attributes",
        ] {
            assert!(ws.contains(name), "{name}");
        }
    }

    #[test]
    fn rules_scan_finds_test_functions() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("crates/caster-x");
        std::fs::create_dir_all(c.join("tests")).unwrap();
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname = \"caster-x\"\n").unwrap();
        std::fs::write(
            c.join("src/lib.rs"),
            "#[test]\nfn unit_one() {}\n// #[test]\nfn not_a_test() {}\n",
        )
        .unwrap();
        std::fs::write(
            c.join("tests/it.rs"),
            "#[test]\n#[ignore = \"I2b\"]\nfn integration_two() {}\n#[test] fn inline_three() {}\n",
        )
        .unwrap();
        let names: Vec<String> = scan_tests(dir.path()).unwrap().into_iter().collect();
        assert_eq!(names, ["inline_three", "integration_two", "unit_one"]);
    }

    #[test]
    fn rules_file_of_this_workspace_parses_and_cites_known_ids() {
        let root = crate::util::workspace_root();
        let rules = load(&root).unwrap();
        assert!(
            rules
                .get("R-SEND-01")
                .is_some_and(|r| r.matches_test("arch_no_outbound"))
        );
        assert!(duplicate_findings(&rules).is_empty());
    }
}
