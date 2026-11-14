//! `plugin/` is embedded with `include_dir!` and `methodology/rules.toml` with `include_str!`. Cargo tracks the
//! second by itself but not the first, so the build re-runs when anything under `plugin/` changes: an edited
//! skill, agent or hook always reaches the binary, with a new tree hash (architecture §2, §10.1).

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let plugin = root.join("plugin");
    println!("cargo:rerun-if-changed={}", plugin.display());
    watch(&plugin);
    println!(
        "cargo:rerun-if-changed={}",
        root.join("methodology").join("rules.toml").display()
    );
}

/// Cargo watches a directory's own entries only, so every subdirectory and file is named too: a file edited in
/// place, or added to a nested directory, must also trigger a rebuild.
fn watch(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_dir() {
            watch(&path);
        }
    }
}
