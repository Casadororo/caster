//! Shared by the table tests: the fixture placeholders and file loading.
#![allow(dead_code)]

use std::path::Path;

/// An absolute directory that stands for the machine's root in the fixtures.
pub fn root() -> &'static str {
    if cfg!(windows) { "C:/w" } else { "/w" }
}

/// The same directory as Git Bash writes it.
pub fn posix() -> &'static str {
    if cfg!(windows) { "/c/w" } else { "/w" }
}

/// Substitutes `{root}`, `{posix}` and `{home}`.
pub fn subst(s: &str) -> String {
    s.replace("{home}", &format!("{}/home", root()))
        .replace("{root}", root())
        .replace("{posix}", posix())
}

/// A file of `fixtures/policy`, placeholders substituted, parsed as TOML.
pub fn fixture(name: &str) -> toml::Table {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/policy")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    toml::from_str(&subst(&text)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Merges `over` into `base`: tables merge key by key, any other value replaces.
pub fn merge(base: &mut toml::Table, over: &toml::Table) {
    for (k, v) in over {
        match (base.get_mut(k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Whether a case restricted to one OS runs here.
pub fn runs_here(os: Option<&str>) -> bool {
    match os {
        Some("windows") => cfg!(windows),
        Some("unix") => !cfg!(windows),
        _ => true,
    }
}

/// The terms the executor's world must never see (the guard scan of build-plan §2).
pub const LEAK_TERMS: &[&str] = &[
    "claude",
    "anthropic",
    "opus",
    "sonnet",
    "haiku",
    "orchestrat",
    "caster-ops",
    "projects/",
    "credentials",
];
