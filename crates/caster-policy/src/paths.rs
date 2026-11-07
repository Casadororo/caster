//! Path normalisation (architecture §11): expand `~`, convert `/c/Users/...` to `C:\Users\...` on Windows, strip
//! the `\?\` prefix, resolve against cwd, resolve `..` lexically, and canonicalise the parent when it exists, so
//! that a junction or symlink inside a worktree cannot point out of it. Comparisons are case-insensitive on
//! Windows.

use std::path::{Path, PathBuf};

/// The absolute, normalised form of `raw`. `home` expands `~`; `canon` canonicalises an existing directory.
pub fn normalize(_raw: &str, _cwd: &Path, _home: Option<&Path>, _canon: &dyn Fn(&Path) -> Option<PathBuf>) -> PathBuf {
    todo!("F4")
}
