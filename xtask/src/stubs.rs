//! `xtask stubs`: the `todo!(` stubs left in the workspace's sources, by the slice that owns them (the stub's
//! argument, `todo!("F6")`), and the tests still marked `#[ignore = "<SLICE>"]` (build plan §2: integration removes
//! every such marker; only the `real_*` provider runs stay ignored). It fails while any is left; the release
//! review ends at zero (build plan R1).

use crate::util::{Finding, fail, report, root_or_default};
use crate::workspace::{members, source};
use anyhow::Result;
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct StubsArgs {
    /// Print only the per-slice counts, not each location.
    #[arg(long)]
    pub summary: bool,
    /// Count only the stubs of these slices (repeatable).
    #[arg(long = "slice", value_name = "ID")]
    pub slices: Vec<String>,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// One stub: where it is and the slice its argument names (empty for a bare `todo!()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stub {
    pub path: String,
    pub line: usize,
    pub slice: String,
}

/// Whether byte `pos` of a code line is inside a string literal: an odd number of unescaped quotes before it.
fn in_string(line: &str, pos: usize) -> bool {
    let mut quotes = 0;
    let mut escaped = false;
    for c in line[..pos].chars() {
        match c {
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            '"' if !escaped => quotes += 1,
            _ => {}
        }
        escaped = false;
    }
    quotes % 2 == 1
}

/// Every `todo!(` in the members' `src/` trees, outside comments, string literals and `#[cfg(test)]` items.
pub fn find(root: &Path) -> Result<Vec<Stub>> {
    let re = Regex::new(r#"\btodo!\s*\(\s*(?:"([^"]*)")?"#).expect("stub regex");
    let mut out = Vec::new();
    for m in members(root)? {
        for path in m.rust_files(&["src"]) {
            let src = source(root, &path, true)?;
            for (n, line) in src.lines.iter().enumerate() {
                for c in re.captures_iter(line) {
                    if c.get(0).is_some_and(|m| in_string(line, m.start())) {
                        continue;
                    }
                    out.push(Stub {
                        path: src.rel.clone(),
                        line: n + 1,
                        slice: c.get(1).map_or_else(String::new, |s| s.as_str().to_string()),
                    });
                }
            }
        }
    }
    Ok(out)
}

/// Every `#[ignore` attribute on a test in the members' `src/`, `tests/` and `benches/` trees, outside comments,
/// except on a `real_*` test. The slice is the attribute's reason (`#[ignore = "I2b"]`), empty for a bare one.
pub fn find_ignored(root: &Path) -> Result<Vec<Stub>> {
    let ignore = Regex::new(r#"^\s*#\[ignore\s*(?:=\s*"([^"]*)"\s*)?\]"#).expect("ignore regex");
    let func =
        Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)").expect("fn regex");
    let mut out = Vec::new();
    for m in members(root)? {
        for path in m.rust_files(&["src", "tests", "benches"]) {
            let src = source(root, &path, false)?;
            for (n, line) in src.lines.iter().enumerate() {
                let Some(c) = ignore.captures(line) else {
                    continue;
                };
                // The test it marks: the first `fn` after the attribute, on its line or after the attribute block.
                let tail = c.get(0).map_or("", |m| &line[m.end()..]);
                let name = std::iter::once(tail)
                    .chain(src.lines[n + 1..].iter().map(String::as_str))
                    .map(str::trim)
                    .find(|l| !(l.is_empty() || l.starts_with("#[")))
                    .and_then(|l| func.captures(l).map(|f| f[1].to_string()))
                    .unwrap_or_default();
                if name.starts_with("real_") {
                    continue;
                }
                out.push(Stub {
                    path: src.rel.clone(),
                    line: n + 1,
                    slice: c.get(1).map_or_else(String::new, |s| s.as_str().to_string()),
                });
            }
        }
    }
    Ok(out)
}

/// The stub count per slice, sorted by slice.
pub fn by_slice(stubs: &[Stub]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for s in stubs {
        *m.entry(if s.slice.is_empty() {
            "(none)".to_string()
        } else {
            s.slice.clone()
        })
        .or_insert(0) += 1;
    }
    m
}

pub fn run(args: &StubsArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let stubs = match find(&root) {
        Ok(s) => s,
        Err(e) => return fail("stubs", &e),
    };
    let ignored = match find_ignored(&root) {
        Ok(s) => s,
        Err(e) => return fail("stubs", &e),
    };
    let wanted = |s: &Stub| args.slices.is_empty() || args.slices.contains(&s.slice);
    let stubs: Vec<Stub> = stubs.into_iter().filter(wanted).collect();
    let ignored: Vec<Stub> = ignored.into_iter().filter(wanted).collect();
    let counts = by_slice(&stubs);
    for (slice, n) in &counts {
        println!("{slice}: {n}");
    }
    for (slice, n) in by_slice(&ignored) {
        println!("{slice}: {n} ignored test(s)");
    }
    let owner = |s: &Stub| {
        if s.slice.is_empty() {
            "no slice".to_string()
        } else {
            s.slice.clone()
        }
    };
    let findings = if args.summary {
        let mut f = Vec::new();
        if !stubs.is_empty() {
            f.push(Finding::file(
                "",
                "STUB",
                format!("{} todo!() stub(s) left", stubs.len()),
            ));
        }
        if !ignored.is_empty() {
            f.push(Finding::file(
                "",
                "IGNORED",
                format!("{} ignored test(s) left outside real_*", ignored.len()),
            ));
        }
        f
    } else {
        let stub_findings = stubs
            .iter()
            .map(|s| Finding::new(&s.path, s.line, "STUB", format!("todo!() stub of {}", owner(s))));
        let ignored_findings = ignored.iter().map(|s| {
            Finding::new(
                &s.path,
                s.line,
                "IGNORED",
                format!("test ignored for {}; only real_* tests may stay ignored", owner(s)),
            )
        });
        stub_findings.chain(ignored_findings).collect()
    };
    report("stubs", findings, &format!("{} slice(s)", counts.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stubs_are_found_by_slice_outside_comments() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("crates/caster-x");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname = \"caster-x\"\n").unwrap();
        std::fs::write(
            c.join("src/lib.rs"),
            "fn a() { todo!(\"A2\") }\n// todo!(\"F1\") in a comment\nfn b() { todo!() }\nfn c() { todo!( \"A2\" ) }\n\
             const S: &str = \"say todo!() in a \\\"string\\\" todo!(\\\"X\\\")\"; fn d() { todo!(\"B1\") }\n",
        )
        .unwrap();
        let stubs = find(dir.path()).unwrap();
        let lines: Vec<(usize, &str)> = stubs.iter().map(|s| (s.line, s.slice.as_str())).collect();
        assert_eq!(lines, vec![(1, "A2"), (3, ""), (4, "A2"), (5, "B1")]);
        assert!(in_string("let s = \"a todo!(", 13) && !in_string("x(\"a\\\"\"); todo!(", 10));
        let counts = by_slice(&stubs);
        assert_eq!(counts.get("A2"), Some(&2));
        assert_eq!(counts.get("(none)"), Some(&1));
    }

    #[test]
    fn stubs_find_ignored_tests_except_real_runs() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("crates/caster-x");
        std::fs::create_dir_all(c.join("tests")).unwrap();
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname = \"caster-x\"\n").unwrap();
        // The attribute is assembled at run time, so this file holds no line that starts with it.
        let attr = |reason: &str| format!("#[{}{reason}]", concat!("ign", "ore"));
        std::fs::write(
            c.join("tests/it.rs"),
            format!(
                "#[test]\n{}\nfn waits_for_integration() {{}}\n\n#[test]\n{}\n#[cfg(unix)]\nfn real_provider_run() {{}}\n// {}\nfn commented() {{}}\n",
                attr(" = \"I2b\""),
                attr(" = \"live\""),
                attr(""),
            ),
        )
        .unwrap();
        std::fs::write(
            c.join("src/lib.rs"),
            format!(
                "#[cfg(test)]\nmod tests {{\n    #[test]\n    {}\n    fn bare() {{}}\n}}\n",
                attr("")
            ),
        )
        .unwrap();
        let found = find_ignored(dir.path()).unwrap();
        let got: Vec<(&str, usize, &str)> = found
            .iter()
            .map(|s| (s.path.as_str(), s.line, s.slice.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("crates/caster-x/src/lib.rs", 4, ""),
                ("crates/caster-x/tests/it.rs", 2, "I2b")
            ]
        );
    }
}
