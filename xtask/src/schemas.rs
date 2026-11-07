//! `xtask schemas`: writes the JSON Schema (draft 2020-12) of every data contract of architecture §6.4 to
//! `schemas/v<major>/<name>.json`, from `caster_contracts::schemas()`. `--check` writes nothing and fails on any
//! drift: a missing, changed or stale file.
//!
//! A contract `caster.status.card/1` lands in `schemas/v1/caster.status.card.json`; the envelope `caster/1` in
//! `schemas/v1/caster.json`. The JSON is pretty-printed with LF endings and a final newline, so the files are
//! byte-identical on every OS.

use crate::util::{Finding, fail, files_with_ext, read_optional, rel, report, root_or_default, write_if_changed};
use anyhow::{Result, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The schema directory, relative to the repository root.
pub const SCHEMA_DIR: &str = "schemas";

#[derive(Debug, Clone, Default, clap::Args)]
pub struct SchemasArgs {
    /// Write nothing; fail when a file is missing, differs or is stale.
    #[arg(long)]
    pub check: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// The file a contract's schema goes to, relative to the repository root: `schemas/v<major>/<name>.json`.
pub fn schema_path(contract: &str) -> Result<String> {
    let Some((name, major)) = contract.rsplit_once('/') else {
        bail!("contract {contract:?} has no /<major> suffix");
    };
    if name.is_empty() || major.is_empty() || !major.chars().all(|c| c.is_ascii_digit()) {
        bail!("contract {contract:?} is not <name>/<major>");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        bail!("contract {contract:?} has characters that cannot form a file name");
    }
    Ok(format!("{SCHEMA_DIR}/v{major}/{name}.json"))
}

/// Every schema file to write: relative path → content.
pub fn rendered<S: serde::Serialize>(catalog: &[(&'static str, S)]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (name, schema) in catalog {
        let path = schema_path(name)?;
        let mut text = serde_json::to_string_pretty(schema)?;
        text.push('\n');
        if out.insert(path.clone(), text).is_some() {
            bail!("two contracts map to {path}");
        }
    }
    Ok(out)
}

/// Compares the rendered schemas with the files under `root`.
pub fn drift(root: &Path, want: &BTreeMap<String, String>) -> Result<Vec<Finding>> {
    let mut findings = Vec::new();
    for (path, text) in want {
        match read_optional(&root.join(path))? {
            None => findings.push(Finding::file(path, "SCHEMA", "missing; run `cargo xtask schemas`")),
            Some(have) if have != *text => findings.push(Finding::file(
                path,
                "SCHEMA",
                "differs from the contract; run `cargo xtask schemas`",
            )),
            Some(_) => {}
        }
    }
    for file in files_with_ext(&root.join(SCHEMA_DIR), "json") {
        let r = rel(root, &file);
        if !want.contains_key(&r) {
            findings.push(Finding::file(
                r,
                "SCHEMA",
                "stale: no contract has this name; run `cargo xtask schemas`",
            ));
        }
    }
    Ok(findings)
}

/// Writes the schemas and removes stale files; returns (written, removed).
pub fn write(root: &Path, want: &BTreeMap<String, String>) -> Result<(usize, usize)> {
    let mut written = 0;
    for (path, text) in want {
        if write_if_changed(&root.join(path), text)? {
            written += 1;
        }
    }
    let mut removed = 0;
    for file in files_with_ext(&root.join(SCHEMA_DIR), "json") {
        if !want.contains_key(&rel(root, &file)) {
            std::fs::remove_file(&file)?;
            removed += 1;
        }
    }
    Ok((written, removed))
}

pub fn run(args: &SchemasArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let want = match rendered(&caster_contracts::schemas()) {
        Ok(w) => w,
        Err(e) => return fail("schemas", &e),
    };
    if args.check {
        match drift(&root, &want) {
            Ok(f) => report("schemas --check", f, &format!("{} contracts", want.len())),
            Err(e) => fail("schemas", &e),
        }
    } else {
        match write(&root, &want) {
            Ok((written, removed)) => {
                println!(
                    "schemas: {} contracts, {written} file(s) written, {removed} stale file(s) removed",
                    want.len()
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail("schemas", &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_paths_follow_the_contract_major() {
        assert_eq!(schema_path("caster/1").unwrap(), "schemas/v1/caster.json");
        assert_eq!(
            schema_path("caster.status.card/1").unwrap(),
            "schemas/v1/caster.status.card.json"
        );
        assert_eq!(schema_path("caster.next/2").unwrap(), "schemas/v2/caster.next.json");
        assert!(schema_path("caster.next").is_err());
        assert!(schema_path("../x/1").is_err());
        assert!(schema_path("a/b").is_err());
    }

    #[test]
    fn schemas_cover_the_whole_catalog_once() {
        let catalog = caster_contracts::schemas();
        let files = rendered(&catalog).unwrap();
        assert_eq!(files.len(), catalog.len());
        assert!(files.contains_key("schemas/v1/caster.status.card.json"));
        for text in files.values() {
            assert!(text.ends_with("}\n") && !text.contains('\r'));
            let v: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(v["$schema"], "https://json-schema.org/draft/2020-12/schema");
        }
    }

    #[test]
    fn schemas_check_reports_missing_changed_and_stale() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = caster_contracts::schemas();
        let want = rendered(&catalog[..2]).unwrap();
        assert_eq!(drift(dir.path(), &want).unwrap().len(), 2);
        assert_eq!(write(dir.path(), &want).unwrap(), (2, 0));
        assert!(drift(dir.path(), &want).unwrap().is_empty());
        let first = want.keys().next().unwrap().clone();
        std::fs::write(dir.path().join(&first), "{}\n").unwrap();
        std::fs::write(dir.path().join("schemas/v1/old.json"), "{}\n").unwrap();
        let f = drift(dir.path(), &want).unwrap();
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f.iter().any(|x| x.path == first && x.message.starts_with("differs")));
        assert!(
            f.iter()
                .any(|x| x.path == "schemas/v1/old.json" && x.message.starts_with("stale"))
        );
        assert_eq!(write(dir.path(), &want).unwrap(), (1, 1));
        assert!(drift(dir.path(), &want).unwrap().is_empty());
    }
}
