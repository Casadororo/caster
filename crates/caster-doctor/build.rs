//! Embeds the Claude Code facts files (architecture §20) and records the target triple.
//!
//! The facts live in `fixtures/claude-code-facts.toml` once integration merges them, and in one file per slice
//! under `fixtures/claude-code-facts/` until then. Doctor check `FCT001` reads every one of them, so this script
//! generates `facts.rs` in `OUT_DIR`: a list of `(file name, contents)` pairs, each embedded with `include_str!`.
//! A missing file or directory embeds nothing, so a build never depends on which facts exist yet.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"));
    std::fs::write(out_dir.join("facts.rs"), facts(&repo.join("fixtures"))).expect("write facts.rs");

    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=CASTER_DOCTOR_TARGET={target}");
    println!("cargo:rerun-if-env-changed=CASTER_BUILD_COMMIT");
}

/// An absolute path for `include_str!` / `include_bytes!`.
fn absolute(p: &Path) -> String {
    p.canonicalize()
        .unwrap_or_else(|_| p.to_path_buf())
        .display()
        .to_string()
}

/// The source of `facts.rs`.
fn facts(root: &Path) -> String {
    let merged = root.join("claude-code-facts.toml");
    let dir = root.join("claude-code-facts");
    println!("cargo:rerun-if-changed={}", merged.display());
    println!("cargo:rerun-if-changed={}", dir.display());

    let mut files: Vec<PathBuf> = Vec::new();
    if merged.is_file() {
        files.push(merged);
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut slice_files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "toml"))
            .collect();
        slice_files.sort();
        for f in &slice_files {
            println!("cargo:rerun-if-changed={}", f.display());
        }
        files.extend(slice_files);
    }

    let mut out = String::from("/// The embedded Claude Code facts files: (file name, contents).\n");
    out.push_str("pub(crate) const FACT_FILES: &[(&str, &str)] = &[\n");
    for f in &files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = writeln!(out, "    ({name:?}, include_str!({:?})),", absolute(f));
    }
    out.push_str("];\n");
    out
}
