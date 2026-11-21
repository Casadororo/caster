//! `xtask guard-scan`: proves that a release `caster` carries no test endpoint (R-CRED-01).
//!
//! GS002 proves something only when the crates with a `canary-endpoint` feature put the marker in the code that
//! feature compiles. guard-scan looks for it in their sources and prints a note naming every such crate whose
//! sources lack it: for those, a clean release `caster` is no evidence.

use crate::util::{Finding, cargo, fail, output, report, root_or_default, target_dir};
use crate::workspace::{members, source};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The string a build with a `canary-endpoint` feature carries; a release `caster` must not contain it.
pub const CANARY_MARKER: &str = "caster-canary-endpoint";

#[derive(Debug, Clone, Default, clap::Args)]
pub struct GuardScanArgs {
    /// Scan the binary already built instead of building it.
    #[arg(long)]
    pub no_build: bool,
    /// The release caster binary to check for the canary marker (implies not building it).
    #[arg(long, value_name = "FILE")]
    pub caster: Option<PathBuf>,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// The cargo feature whose code must carry [`CANARY_MARKER`].
pub const CANARY_FEATURE: &str = "canary-endpoint";

/// Each workspace crate that declares the `canary-endpoint` feature, with whether its shipped sources (comments
/// and `#[cfg(test)]` items left out) contain [`CANARY_MARKER`].
pub fn canary_emitters(root: &Path) -> Result<Vec<(String, bool)>> {
    let mut out = Vec::new();
    for m in members(root)? {
        let declares = m
            .manifest
            .get("features")
            .and_then(toml::Value::as_table)
            .is_some_and(|f| f.contains_key(CANARY_FEATURE));
        if !declares {
            continue;
        }
        let mut emits = false;
        for path in m.rust_files(&["src"]) {
            if source(root, &path, true)?
                .lines
                .iter()
                .any(|l| l.contains(CANARY_MARKER))
            {
                emits = true;
                break;
            }
        }
        out.push((m.name, emits));
    }
    Ok(out)
}

/// The note to print when GS002 cannot prove anything for some crate, `None` when every crate with the feature
/// carries the marker.
pub fn emitter_note(emitters: &[(String, bool)]) -> Option<String> {
    if emitters.is_empty() {
        return Some(format!(
            "GS002 has no emitter: no crate declares the {CANARY_FEATURE} feature, so a clean release caster \
             proves nothing"
        ));
    }
    let missing: Vec<&str> = emitters
        .iter()
        .filter(|(_, emits)| !emits)
        .map(|(n, _)| n.as_str())
        .collect();
    (!missing.is_empty()).then(|| {
        format!(
            "GS002 has no emitter in {}: their {CANARY_FEATURE} code does not contain {CANARY_MARKER:?}, so a \
             clean release caster proves nothing for them",
            missing.join(", ")
        )
    })
}

/// One occurrence of a term in a binary: the term, the byte offset and the printable bytes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub term: String,
    pub offset: usize,
    pub context: String,
}

/// Every occurrence of each term in `bytes`, case-insensitively (ASCII), in offset order.
pub fn scan_bytes(bytes: &[u8], terms: &[String]) -> Vec<Hit> {
    let lower = bytes.to_ascii_lowercase();
    let mut hits = Vec::new();
    for term in terms {
        let t = term.as_bytes();
        if t.is_empty() || t.len() > lower.len() {
            continue;
        }
        let mut i = 0;
        while i + t.len() <= lower.len() {
            if lower[i..i + t.len()] == *t {
                hits.push(Hit {
                    term: term.clone(),
                    offset: i,
                    context: context(bytes, i, t.len()),
                });
                i += t.len();
            } else {
                i += 1;
            }
        }
    }
    hits.sort_by_key(|h| h.offset);
    hits
}

/// The printable ASCII around a hit, other bytes shown as `.`.
fn context(bytes: &[u8], at: usize, len: usize) -> String {
    let start = at.saturating_sub(24);
    let end = (at + len + 24).min(bytes.len());
    bytes[start..end]
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '.'
            }
        })
        .collect()
}

/// Builds the release caster (default features only) and returns its path.
fn build_caster(root: &Path) -> Result<PathBuf> {
    let mut cmd = cargo();
    cmd.current_dir(root)
        .args(["build", "-p", "caster", "--release", "--locked", "--bins"]);
    println!("guard-scan: building caster (release)");
    output(&mut cmd, "cargo build -p caster --release")?;
    Ok(target_dir(root)
        .join("release")
        .join(format!("caster{}", std::env::consts::EXE_SUFFIX)))
}

/// GS002: the canary marker in a release caster.
pub fn caster_findings(path: &Path, bytes: &[u8]) -> Vec<Finding> {
    scan_bytes(bytes, &[CANARY_MARKER.to_string()])
        .into_iter()
        .map(|h| {
            Finding::file(
                path.display().to_string(),
                "GS002",
                format!(
                    "the canary-endpoint marker at offset {:#x}: a release build enabled a test feature",
                    h.offset
                ),
            )
        })
        .collect()
}

/// The scan of [`run`]: its findings and its summary.
pub fn run_at(root: &Path, args: &GuardScanArgs) -> Result<(Vec<Finding>, String)> {
    let caster = match &args.caster {
        Some(p) => p.clone(),
        None if args.no_build => target_dir(root)
            .join("release")
            .join(format!("caster{}", std::env::consts::EXE_SUFFIX)),
        None => build_caster(root)?,
    };
    let bytes = std::fs::read(&caster).with_context(|| format!("cannot read {}", caster.display()))?;
    let findings = caster_findings(&caster, &bytes);
    let mut summary = format!("caster {} bytes", bytes.len());
    if let Some(note) = emitter_note(&canary_emitters(root)?) {
        println!("guard-scan: note: {note}");
        summary.push_str(", GS002 unproven");
    }
    Ok((findings, summary))
}

pub fn run(args: &GuardScanArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match run_at(&root, args) {
        Ok((f, summary)) => report("guard-scan", f, &summary),
        Err(e) => fail("guard-scan", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_scan_flags_the_canary_marker() {
        assert!(caster_findings(Path::new("caster"), b"clean release binary").is_empty());
        let f = caster_findings(Path::new("caster"), b"..CASTER-CANARY-ENDPOINT..");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].rule, "GS002");
        assert_eq!(f[0].message.matches("offset").count(), 1);
    }

    #[test]
    fn guard_scan_reads_fixture_binaries_without_building() {
        let dir = tempfile::tempdir().unwrap();
        let caster = dir.path().join("caster.bin");
        std::fs::write(&caster, b"\x7fELF caster-canary-endpoint\x00").unwrap();
        let args = GuardScanArgs {
            caster: Some(caster),
            ..GuardScanArgs::default()
        };
        let (f, _) = run_at(dir.path(), &args).unwrap();
        assert_eq!(f.iter().map(|x| x.rule.as_str()).collect::<Vec<_>>(), ["GS002"]);
    }

    #[test]
    fn the_guard_scan_keeps_gs002_for_caster_claude() {
        let dir = tempfile::tempdir().unwrap();
        let krate = |name: &str, features: &str, src: &str| {
            let d = dir.path().join("crates").join(name);
            std::fs::create_dir_all(d.join("src")).unwrap();
            std::fs::write(
                d.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\n{features}"),
            )
            .unwrap();
            std::fs::write(d.join("src/lib.rs"), src).unwrap();
        };
        assert_eq!(canary_emitters(dir.path()).unwrap(), []);
        assert!(emitter_note(&[]).unwrap().contains("no crate declares"));

        let feature = "[features]\ncanary-endpoint = []\n";
        krate(
            "caster-claude",
            feature,
            "#[cfg(feature = \"canary-endpoint\")]\npub static MARK: &str = \"caster-canary-endpoint\";\n",
        );
        // A comment or a test module does not count: neither reaches a build with the feature on.
        krate(
            "caster-formats",
            feature,
            "// caster-canary-endpoint\n#[cfg(test)]\nmod tests { const M: &str = \"caster-canary-endpoint\"; }\n",
        );
        krate("caster-io", "", "pub static MARK: &str = \"caster-canary-endpoint\";\n");
        let emitters = canary_emitters(dir.path()).unwrap();
        assert_eq!(
            emitters,
            [
                ("caster-claude".to_string(), true),
                ("caster-formats".to_string(), false)
            ]
        );
        let note = emitter_note(&emitters).unwrap();
        assert!(note.contains("no emitter in caster-formats:"), "{note}");
        assert!(!note.contains("caster-claude"), "{note}");
        assert_eq!(emitter_note(&[("caster-claude".to_string(), true)]), None);
    }
}
