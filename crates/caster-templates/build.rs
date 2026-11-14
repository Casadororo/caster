//! `templates/` is embedded with `include_dir!`, which cargo does not track by itself: re-run the build when
//! anything under it changes, so an edited template always reaches the binary (architecture §2).

use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    println!("cargo:rerun-if-changed={}", dir.display());
    watch(&dir);
}

/// Cargo watches a directory's own entries only, so every subdirectory and file is named too: a template
/// edited in place, or added to a nested directory, must also trigger a rebuild.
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
