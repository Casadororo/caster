//! The workspace as the checks see it: member manifests (`crates/*/Cargo.toml` and `xtask/Cargo.toml`), their
//! dependency tables, and their Rust sources.

use crate::util::{code_lines, rel};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// One workspace member.
#[derive(Debug, Clone)]
pub struct Member {
    /// The package name.
    pub name: String,
    /// The member dir.
    pub dir: PathBuf,
    /// The member dir relative to the root, with forward slashes (`crates/caster-io`).
    pub rel: String,
    /// The parsed `Cargo.toml`.
    pub manifest: toml::Table,
}

/// Which dependency tables to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
}

impl DepKind {
    fn table(self) -> &'static str {
        match self {
            DepKind::Normal => "dependencies",
            DepKind::Dev => "dev-dependencies",
            DepKind::Build => "build-dependencies",
        }
    }
}

impl Member {
    /// The dependencies of one kind, as `(name, spec)`, including `[target.*.<table>]`. A renamed dependency
    /// (`foo = { package = "bar" }`) is reported by its package name.
    pub fn deps(&self, kind: DepKind) -> Vec<(String, toml::Value)> {
        let mut out = Vec::new();
        let mut take = |table: Option<&toml::Value>| {
            if let Some(t) = table.and_then(toml::Value::as_table) {
                for (k, v) in t {
                    let name = v
                        .get("package")
                        .and_then(toml::Value::as_str)
                        .map_or_else(|| k.clone(), str::to_string);
                    out.push((name, v.clone()));
                }
            }
        };
        take(self.manifest.get(kind.table()));
        if let Some(targets) = self.manifest.get("target").and_then(toml::Value::as_table) {
            for spec in targets.values() {
                take(spec.get(kind.table()));
            }
        }
        out
    }

    /// The names of every dependency, of every kind.
    pub fn all_dep_names(&self) -> Vec<String> {
        let mut names: Vec<String> = [DepKind::Normal, DepKind::Dev, DepKind::Build]
            .into_iter()
            .flat_map(|k| self.deps(k).into_iter().map(|(n, _)| n))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The Rust files of the member under the given subdirs (`src`, `tests`, …), sorted.
    pub fn rust_files(&self, subdirs: &[&str]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for sub in subdirs {
            out.extend(crate::util::files_with_ext(&self.dir.join(sub), "rs"));
        }
        out.sort();
        out
    }
}

/// Every member of the workspace at `root`, sorted by name: each `crates/<dir>/Cargo.toml`, then `xtask`.
pub fn members(root: &Path) -> Result<Vec<Member>> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let crates = root.join("crates");
    if crates.is_dir() {
        for entry in std::fs::read_dir(&crates).with_context(|| format!("cannot list {}", crates.display()))? {
            let path = entry?.path();
            if path.join("Cargo.toml").is_file() {
                dirs.push(path);
            }
        }
    }
    if root.join("xtask/Cargo.toml").is_file() {
        dirs.push(root.join("xtask"));
    }
    let mut out = Vec::new();
    for dir in dirs {
        let path = dir.join("Cargo.toml");
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let manifest: toml::Table =
            toml::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))?;
        let name = manifest
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            .with_context(|| format!("{} has no package.name", path.display()))?
            .to_string();
        out.push(Member {
            name,
            rel: rel(root, &dir),
            dir,
            manifest,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// One source file read for pattern checks: its path relative to the root, and its code lines (comments
/// blanked; with `skip_tests`, `#[cfg(test)]` items blanked too).
#[derive(Debug, Clone)]
pub struct Source {
    pub rel: String,
    pub lines: Vec<String>,
}

/// Reads a Rust file for pattern checks.
pub fn source(root: &Path, path: &Path, skip_tests: bool) -> Result<Source> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut lines = code_lines(&text);
    if skip_tests {
        blank_test_items(&mut lines);
    }
    Ok(Source {
        rel: rel(root, path),
        lines,
    })
}

/// Blanks every item annotated `#[cfg(test)]` (a test module or function), by brace depth. String and char
/// literals are ignored when counting braces. An item whose braces never close blanks the rest of the file.
pub fn blank_test_items(lines: &mut [String]) {
    let literal = regex::Regex::new(r#""(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)'"#).expect("literal regex");
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() != "#[cfg(test)]" {
            i += 1;
            continue;
        }
        // Blank from the attribute to the end of the item it annotates.
        let mut depth: i64 = 0;
        let mut opened = false;
        let mut j = i;
        while j < lines.len() {
            let stripped = literal.replace_all(&lines[j], "");
            for c in stripped.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            let ends_without_body = !opened && j > i && stripped.trim_end().ends_with(';');
            lines[j].clear();
            j += 1;
            if (opened && depth <= 0) || ends_without_body {
                break;
            }
        }
        i = j;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_blank_test_items_removes_test_modules_only() {
        let mut lines: Vec<String> = [
            "fn real() { let s = \"}\"; }",
            "#[cfg(test)]",
            "mod tests {",
            "    fn t() { let c = '{'; }",
            "}",
            "fn after() {}",
            "#[cfg(test)]",
            "use std::env;",
            "fn last() {}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        blank_test_items(&mut lines);
        assert_eq!(lines[0], "fn real() { let s = \"}\"; }");
        assert!(lines[1..5].iter().all(String::is_empty), "{lines:?}");
        assert_eq!(lines[5], "fn after() {}");
        assert!(lines[6].is_empty() && lines[7].is_empty());
        assert_eq!(lines[8], "fn last() {}");
    }

    #[test]
    fn workspace_members_read_names_and_deps() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("crates/alpha")).unwrap();
        std::fs::write(
            root.join("crates/alpha/Cargo.toml"),
            "[package]\nname = \"alpha\"\n[dependencies]\nserde = \"1\"\nnet = { package = \"ureq\", version = \"3\" }\n\
             [target.'cfg(windows)'.dependencies]\nwinapi = \"0.3\"\n[dev-dependencies]\ntempfile = \"3\"\n",
        )
        .unwrap();
        let m = members(root).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].rel, "crates/alpha");
        let normal: Vec<String> = m[0].deps(DepKind::Normal).into_iter().map(|(n, _)| n).collect();
        assert_eq!(normal, ["ureq", "serde", "winapi"], "by key: net, serde, winapi");
        assert_eq!(m[0].deps(DepKind::Dev)[0].0, "tempfile");
        assert_eq!(m[0].all_dep_names(), ["serde", "tempfile", "ureq", "winapi"]);
    }
}
