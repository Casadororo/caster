//! Embeds the Claude Code facts files (architecture §20) and the plugin tree, and records the target triple.
//!
//! The facts live in `fixtures/claude-code-facts.toml` once integration merges them, and in one file per slice
//! under `fixtures/claude-code-facts/` until then. Doctor check `FCT001` reads every one of them, so this script
//! generates `facts.rs` in `OUT_DIR`: a list of `(file name, contents)` pairs, each embedded with `include_str!`.
//! A missing file or directory embeds nothing, so a build never depends on which facts exist yet.
//!
//! It also generates `plugin_files.rs`: every file under `plugin/` as `(path under plugin/, bytes)`, sorted by
//! path, from which `PLG002` and `version` compute the binary's plugin tree hash (a shim until the context
//! carries the hash, see `checks::plugin::binary_plugin_tree`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"));
    std::fs::write(out_dir.join("facts.rs"), facts(&repo.join("fixtures"))).expect("write facts.rs");
    std::fs::write(out_dir.join("plugin_files.rs"), plugin_files(&repo.join("plugin"))).expect("write plugin_files.rs");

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

/// The source of `plugin_files.rs`. Cargo watches a directory's own entries only, so every subdirectory and file
/// is named too: a file edited in place, or added to a nested directory, changes the tree hash.
fn plugin_files(plugin: &Path) -> String {
    println!("cargo:rerun-if-changed={}", plugin.display());
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    collect(plugin, plugin, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = String::from("/// The embedded plugin tree: (path under plugin/, bytes), sorted by path.\n");
    out.push_str("pub(crate) const PLUGIN_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, path) in &files {
        let _ = writeln!(out, "    ({rel:?}, include_bytes!({:?})),", absolute(path));
    }
    out.push_str("];\n");
    out
}

/// Every file under `dir`, as (path relative to `root` with `/` separators, path). A name that is not UTF-8 is
/// left out, as the plugin embedding of `caster setup` leaves it out. Dotfiles are kept and an empty directory
/// adds nothing, as with caster-adopt's `include_dir!` walk; the test `doctor_embedded_plugin_is_the_whole_tree`
/// compares the result with the tree on disk.
fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_dir() {
            collect(root, &path, out);
        } else if path.is_file()
            && let Some(rel) = path.strip_prefix(root).ok().and_then(Path::to_str)
        {
            out.push((rel.replace('\\', "/"), path.clone()));
        }
    }
}
