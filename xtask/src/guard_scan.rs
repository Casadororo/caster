//! `xtask guard-scan`: proves that the executor guard names nothing of the primary, and that a release `caster`
//! carries no test endpoint (architecture §2, R-EXEC-01, R-CRED-01).
//!
//! 1. Builds `caster-guard` alone, in release, in its own target dir (`<target>/guard-scan`), because cargo
//!    unifies features across one invocation and the guard needs caster-policy without `primary`. The build
//!    remaps the home, cargo home and workspace paths (`--remap-path-prefix`), so dependency paths in panic
//!    strings cannot trip the scan.
//! 2. Scans the guard binary, case-insensitively, for `caster_contracts::LEAK_TERMS` plus `projects/` and
//!    `credentials` (GS001).
//! 3. Builds the release `caster` and fails when it contains the `canary-endpoint` marker (GS002).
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
/// Terms the guard scan adds to the leak terms (architecture §2).
pub const GUARD_EXTRA_TERMS: &[&str] = &["projects/", "credentials"];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct GuardScanArgs {
    /// Scan the binaries already built instead of building them.
    #[arg(long)]
    pub no_build: bool,
    /// The guard binary to scan (implies not building it).
    #[arg(long, value_name = "FILE")]
    pub guard: Option<PathBuf>,
    /// The release caster binary to check for the canary marker (implies not building it).
    #[arg(long, value_name = "FILE")]
    pub caster: Option<PathBuf>,
    /// Skip the release caster check.
    #[arg(long)]
    pub skip_caster: bool,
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

/// Every term the guard binary must not contain, lowercased.
pub fn guard_terms() -> Vec<String> {
    let mut t: Vec<String> = caster_contracts::LEAK_TERMS
        .iter()
        .chain(GUARD_EXTRA_TERMS)
        .map(|s| s.to_ascii_lowercase())
        .collect();
    t.sort();
    t.dedup();
    t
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

/// The `--remap-path-prefix` flags for the guard build: the home, the cargo home and the workspace root.
/// rustc applies the last matching flag, so the most specific paths come last.
pub fn remap_flags(home: Option<&Path>, cargo_home: Option<&Path>, root: &Path) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(h) = home {
        flags.push(format!("--remap-path-prefix={}=/home", h.display()));
    }
    if let Some(c) = cargo_home {
        flags.push(format!("--remap-path-prefix={}=/cargo", c.display()));
    }
    flags.push(format!("--remap-path-prefix={}=/src", root.display()));
    flags
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The rustc flags of every guard build: `RUSTFLAGS`, then the [`remap_flags`] of this machine. They go to cargo
/// as `CARGO_ENCODED_RUSTFLAGS` (joined with `\u{1f}`), whose encoded form keeps paths with spaces whole; `xtask
/// install` and `xtask dist` build the guard with the same flags.
pub fn guard_rustflags(root: &Path) -> Vec<String> {
    let cargo_home = std::env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".cargo")));
    let mut rustflags: Vec<String> = std::env::var("RUSTFLAGS")
        .ok()
        .map(|f| f.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    rustflags.extend(remap_flags(home_dir().as_deref(), cargo_home.as_deref(), root));
    rustflags
}

/// The guard binary [`build_guard`] writes.
pub fn built_guard(root: &Path) -> PathBuf {
    target_dir(root)
        .join("guard-scan")
        .join("release")
        .join(format!("caster-guard{}", std::env::consts::EXE_SUFFIX))
}

/// Builds the release guard alone, in `<target>/guard-scan`, with [`guard_rustflags`], and returns its path.
pub fn build_guard(root: &Path) -> Result<PathBuf> {
    let target = target_dir(root).join("guard-scan");
    let mut cmd = cargo();
    cmd.current_dir(root)
        .args(["build", "-p", "caster-guard", "--release", "--locked", "--target-dir"])
        .arg(&target)
        .env("CARGO_ENCODED_RUSTFLAGS", guard_rustflags(root).join("\u{1f}"))
        .env_remove("RUSTFLAGS");
    println!("guard-scan: building caster-guard alone (release)");
    output(&mut cmd, "cargo build -p caster-guard --release")?;
    Ok(built_guard(root))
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

/// GS001: the guard's hits.
pub fn guard_findings(path: &Path, bytes: &[u8]) -> Vec<Finding> {
    scan_bytes(bytes, &guard_terms())
        .into_iter()
        .map(|h| {
            Finding::file(
                path.display().to_string(),
                "GS001",
                format!("{:?} at offset {:#x}: {}", h.term, h.offset, h.context),
            )
        })
        .collect()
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
    let guard = match &args.guard {
        Some(p) => p.clone(),
        None if args.no_build => built_guard(root),
        None => build_guard(root)?,
    };
    let bytes = std::fs::read(&guard).with_context(|| format!("cannot read {}", guard.display()))?;
    let mut f = guard_findings(&guard, &bytes);
    let mut summary = format!("caster-guard {} bytes, {} terms", bytes.len(), guard_terms().len());
    if !args.skip_caster {
        let caster = match &args.caster {
            Some(p) => p.clone(),
            None if args.no_build => target_dir(root)
                .join("release")
                .join(format!("caster{}", std::env::consts::EXE_SUFFIX)),
            None => build_caster(root)?,
        };
        let bytes = std::fs::read(&caster).with_context(|| format!("cannot read {}", caster.display()))?;
        f.extend(caster_findings(&caster, &bytes));
        summary.push_str(&format!(", caster {} bytes", bytes.len()));
        if let Some(note) = emitter_note(&canary_emitters(root)?) {
            println!("guard-scan: note: {note}");
            summary.push_str(", GS002 unproven");
        }
    }
    Ok((f, summary))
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
    fn guard_scan_terms_cover_the_leak_terms_and_extras() {
        let t = guard_terms();
        for term in caster_contracts::LEAK_TERMS {
            assert!(t.contains(&term.to_ascii_lowercase()), "{term}");
        }
        assert!(t.contains(&"projects/".to_string()) && t.contains(&"credentials".to_string()));
    }

    #[test]
    fn guard_scan_finds_terms_case_insensitively() {
        let mut bytes = b"\x00\x01neutral text\x00".to_vec();
        assert!(scan_bytes(&bytes, &guard_terms()).is_empty());
        bytes.extend_from_slice(b"path C:\\Users\\x\\PROJECTS/abc\x00uses Sonnet\x00");
        let hits = scan_bytes(&bytes, &guard_terms());
        let terms: Vec<&str> = hits.iter().map(|h| h.term.as_str()).collect();
        assert_eq!(terms, ["projects/", "sonnet"]);
        assert!(hits[0].context.contains("PROJECTS/abc"), "{:?}", hits[0]);
        let f = guard_findings(Path::new("caster-guard"), &bytes);
        assert_eq!(f.len(), 2);
        assert!(f.iter().all(|x| x.rule == "GS001"));
    }

    #[test]
    fn guard_scan_flags_the_canary_marker() {
        assert!(caster_findings(Path::new("caster"), b"clean release binary").is_empty());
        let f = caster_findings(Path::new("caster"), b"..CASTER-CANARY-ENDPOINT..");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].rule, "GS002");
    }

    #[test]
    fn guard_scan_reads_fixture_binaries_without_building() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join("guard.bin");
        let caster = dir.path().join("caster.bin");
        std::fs::write(&guard, b"\x7fELF neutral guard\x00").unwrap();
        std::fs::write(&caster, b"\x7fELF caster-canary-endpoint\x00").unwrap();
        let args = GuardScanArgs {
            guard: Some(guard),
            caster: Some(caster),
            ..GuardScanArgs::default()
        };
        let (f, _) = run_at(dir.path(), &args).unwrap();
        assert_eq!(f.iter().map(|x| x.rule.as_str()).collect::<Vec<_>>(), ["GS002"]);
    }

    #[test]
    fn guard_scan_notes_crates_without_a_canary_emitter() {
        let dir = tempfile::tempdir().unwrap();
        let krate = |name: &str, features: &str, src: &str| {
            let d = dir.path().join("crates").join(name);
            std::fs::create_dir_all(d.join("src")).unwrap();
            std::fs::write(
                d.join("Cargo.toml"),
                format!(
                    "[package]
name = \"{name}\"
{features}"
                ),
            )
            .unwrap();
            std::fs::write(d.join("src/lib.rs"), src).unwrap();
        };
        assert_eq!(canary_emitters(dir.path()).unwrap(), []);
        assert!(emitter_note(&[]).unwrap().contains("no crate declares"));

        let feature = "[features]
canary-endpoint = []
";
        krate(
            "caster-claude",
            feature,
            "#[cfg(feature = \"canary-endpoint\")]
pub static MARK: &str = \"caster-canary-endpoint\";
",
        );
        // A comment or a test module does not count: neither reaches a build with the feature on.
        krate(
            "caster-formats",
            feature,
            "// caster-canary-endpoint
#[cfg(test)]
mod tests { const M: &str = \"caster-canary-endpoint\"; }
",
        );
        krate(
            "caster-io",
            "",
            "pub static MARK: &str = \"caster-canary-endpoint\";
",
        );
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

    #[test]
    fn guard_scan_remaps_the_most_specific_paths_last() {
        let root = Path::new("/w/caster");
        let flags = remap_flags(Some(Path::new("/h/u")), Some(Path::new("/h/u/.cargo")), root);
        assert_eq!(
            flags,
            [
                "--remap-path-prefix=/h/u=/home",
                "--remap-path-prefix=/h/u/.cargo=/cargo",
                "--remap-path-prefix=/w/caster=/src"
            ]
        );
    }
}
