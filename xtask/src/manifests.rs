//! `xtask manifests`: keeps every version in sync with `[workspace.package] version` of the root `Cargo.toml`.
//!
//! - Every member inherits `version`, `edition`, `rust-version` and `publish` from the workspace (MAN001).
//! - `Cargo.lock` records the workspace version for every workspace package (MAN002).
//! - `plugin/.claude-plugin/plugin.json` and the `caster` entry of `.claude-plugin/marketplace.json` carry the
//!   workspace version (MAN003), so the plugin version always equals the binary version (architecture §10.1).
//! - The desktop app carries the workspace version too (docs/design/app.md §5.7): its own `[workspace.package]
//!   version` in `crates/caster-app/Cargo.toml` (MAN004, checked only), `tauri.conf.json` and `app/package.json`
//!   (MAN003, synced like the plugin).
//!
//! Without `--check` the command rewrites the plugin and marketplace versions in place (only the version
//! string changes, so the files keep their layout). Member manifests and the lock file are only checked: cargo
//! owns them.

use crate::util::{Finding, fail, read_optional, report, root_or_default};
use crate::workspace::members;
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The plugin manifest, relative to the root.
pub const PLUGIN_JSON: &str = "plugin/.claude-plugin/plugin.json";
/// The marketplace manifest, relative to the root.
pub const MARKETPLACE_JSON: &str = ".claude-plugin/marketplace.json";
/// The plugin's name in the marketplace.
pub const PLUGIN_NAME: &str = "caster";
/// The desktop app's manifest: a workspace of its own, so its version is its own `[workspace.package] version`.
pub const APP_CARGO_TOML: &str = "crates/caster-app/Cargo.toml";
/// The desktop app's Tauri config.
pub const APP_TAURI_CONF: &str = "crates/caster-app/tauri.conf.json";
/// The desktop app's frontend package.
pub const APP_PACKAGE_JSON: &str = "app/package.json";
/// The package keys every member inherits from the workspace.
const INHERITED: &[&str] = &["version", "edition", "rust-version", "publish"];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct ManifestsArgs {
    /// Write nothing; fail on any version that differs from the workspace version.
    #[arg(long)]
    pub check: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// `[workspace.package] version` of the root manifest.
pub fn workspace_version(root: &Path) -> Result<String> {
    let path = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let t: toml::Table = toml::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))?;
    t.get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
        .context("the root Cargo.toml has no [workspace.package] version")
}

/// MAN001: members inherit the shared package keys.
pub fn member_findings(root: &Path) -> Result<Vec<Finding>> {
    let mut f = Vec::new();
    for m in members(root)? {
        let pkg = m.manifest.get("package");
        for key in INHERITED {
            let inherits = pkg
                .and_then(|p| p.get(*key))
                .and_then(|v| v.get("workspace"))
                .and_then(toml::Value::as_bool)
                == Some(true);
            if !inherits {
                f.push(Finding::file(
                    format!("{}/Cargo.toml", m.rel),
                    "MAN001",
                    format!("package.{key} must be `{key}.workspace = true`"),
                ));
            }
        }
    }
    Ok(f)
}

/// MAN002: the lock file records the workspace version for each workspace package (no `source`).
pub fn lock_findings(root: &Path, version: &str) -> Result<Vec<Finding>> {
    let Some(text) = read_optional(&root.join("Cargo.lock"))? else {
        return Ok(vec![Finding::file(
            "Cargo.lock",
            "MAN002",
            "missing; run a cargo build",
        )]);
    };
    let lock: toml::Table = toml::from_str(&text).context("cannot parse Cargo.lock")?;
    let names: Vec<String> = members(root)?.into_iter().map(|m| m.name).collect();
    let mut f = Vec::new();
    for pkg in lock
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = pkg.get("name").and_then(toml::Value::as_str).unwrap_or_default();
        if pkg.get("source").is_some() || !names.iter().any(|n| n == name) {
            continue;
        }
        let have = pkg.get("version").and_then(toml::Value::as_str).unwrap_or_default();
        if have != version {
            f.push(Finding::file(
                "Cargo.lock",
                "MAN002",
                format!("{name} is {have}, the workspace is {version}; run a cargo build"),
            ));
        }
    }
    Ok(f)
}

/// MAN004: the app's own workspace version (`crates/caster-app/Cargo.toml`), when the app exists.
pub fn app_cargo_findings(root: &Path, version: &str) -> Result<Vec<Finding>> {
    let Some(text) = read_optional(&root.join(APP_CARGO_TOML))? else {
        return Ok(Vec::new());
    };
    let t: toml::Table = toml::from_str(&text).with_context(|| format!("cannot parse {APP_CARGO_TOML}"))?;
    let have = t
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str);
    Ok(match have {
        Some(v) if v == version => Vec::new(),
        have => vec![Finding::file(
            APP_CARGO_TOML,
            "MAN004",
            format!(
                "the app's [workspace.package] version is {}, the workspace is {version}; set it by hand",
                have.unwrap_or("missing")
            ),
        )],
    })
}

/// The version of the plugin manifest's top level.
fn plugin_version(v: &serde_json::Value) -> Option<&str> {
    v.get("version").and_then(serde_json::Value::as_str)
}

/// The version of the `caster` entry of the marketplace.
fn marketplace_version(v: &serde_json::Value) -> Option<&str> {
    v.get("plugins")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(serde_json::Value::as_str) == Some(PLUGIN_NAME))?
        .get("version")
        .and_then(serde_json::Value::as_str)
}

/// Rewrites one `"version": "…"` string of `text` so that `get` reads `version`, touching nothing else.
/// Returns `None` when no single occurrence achieves it.
pub fn set_json_version(text: &str, version: &str, get: fn(&serde_json::Value) -> Option<&str>) -> Option<String> {
    let re = Regex::new(r#"("version"\s*:\s*)"[^"\\]*""#).expect("version regex");
    for m in re.captures_iter(text) {
        let whole = m.get(0)?;
        let prefix = m.get(1)?.as_str();
        let candidate = format!(
            "{}{prefix}\"{version}\"{}",
            &text[..whole.start()],
            &text[whole.end()..]
        );
        let parsed: serde_json::Value = serde_json::from_str(&candidate).ok()?;
        if get(&parsed) == Some(version) {
            return Some(candidate);
        }
    }
    None
}

/// One JSON manifest to keep in sync.
struct JsonManifest {
    path: &'static str,
    what: &'static str,
    get: fn(&serde_json::Value) -> Option<&str>,
}

const JSON_MANIFESTS: &[JsonManifest] = &[
    JsonManifest {
        path: PLUGIN_JSON,
        what: "the plugin version",
        get: plugin_version,
    },
    JsonManifest {
        path: MARKETPLACE_JSON,
        what: "the caster entry's version",
        get: marketplace_version,
    },
    JsonManifest {
        path: APP_TAURI_CONF,
        what: "the app's Tauri version",
        get: plugin_version,
    },
    JsonManifest {
        path: APP_PACKAGE_JSON,
        what: "the app's frontend version",
        get: plugin_version,
    },
];

/// The state of the JSON manifests: findings, the fixes to write, and the files not present yet.
pub struct JsonState {
    pub findings: Vec<Finding>,
    pub fixes: Vec<(String, String)>,
    pub absent: Vec<&'static str>,
}

/// MAN003: the plugin and marketplace versions. A missing file is reported as absent, not as a finding: both
/// files are created by the plugin slice, and a repository without the plugin has nothing to sync.
pub fn json_state(root: &Path, version: &str) -> Result<JsonState> {
    let mut st = JsonState {
        findings: Vec::new(),
        fixes: Vec::new(),
        absent: Vec::new(),
    };
    for jm in JSON_MANIFESTS {
        let Some(text) = read_optional(&root.join(jm.path))? else {
            st.absent.push(jm.path);
            continue;
        };
        let parsed: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                st.findings
                    .push(Finding::file(jm.path, "MAN003", format!("not valid JSON: {e}")));
                continue;
            }
        };
        match (jm.get)(&parsed) {
            Some(v) if v == version => {}
            have => {
                st.findings.push(Finding::file(
                    jm.path,
                    "MAN003",
                    format!(
                        "{} is {}, the workspace is {version}; run `cargo xtask manifests`",
                        jm.what,
                        have.unwrap_or("missing")
                    ),
                ));
                if let Some(fixed) = set_json_version(&text, version, jm.get) {
                    st.fixes.push((jm.path.to_string(), fixed));
                }
            }
        }
    }
    Ok(st)
}

pub fn run(args: &ManifestsArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match run_at(&root, args.check) {
        Ok(code) => code,
        Err(e) => fail("manifests", &e),
    }
}

fn run_at(root: &Path, check: bool) -> Result<ExitCode> {
    let version = workspace_version(root)?;
    let mut findings = member_findings(root)?;
    findings.extend(lock_findings(root, &version)?);
    findings.extend(app_cargo_findings(root, &version)?);
    let st = json_state(root, &version)?;
    for path in &st.absent {
        println!("manifests: {path} is not present; skipped");
    }
    if check {
        findings.extend(st.findings);
        return Ok(report("manifests --check", findings, &format!("version {version}")));
    }
    let fixed: Vec<&str> = st.fixes.iter().map(|(p, _)| p.as_str()).collect();
    for (path, text) in &st.fixes {
        std::fs::write(root.join(path), text).with_context(|| format!("cannot write {path}"))?;
        println!("manifests: {path} set to {version}");
    }
    // Whatever could not be fixed in place stays a finding.
    findings.extend(st.findings.into_iter().filter(|f| !fixed.contains(&f.path.as_str())));
    if findings.iter().any(|f| f.rule == "MAN003") && st.fixes.is_empty() {
        bail!("cannot set the version in place; edit the manifest by hand");
    }
    Ok(report("manifests", findings, &format!("version {version}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(member_pkg: &str, plugin: &str, market: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n[workspace.package]\nversion = \"0.2.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("crates/caster-a")).unwrap();
        std::fs::write(
            root.join("crates/caster-a/Cargo.toml"),
            format!("[package]\nname = \"caster-a\"\n{member_pkg}"),
        )
        .unwrap();
        std::fs::write(
            root.join("Cargo.lock"),
            "version = 4\n[[package]]\nname = \"caster-a\"\nversion = \"0.2.0\"\n\
             [[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("plugin/.claude-plugin")).unwrap();
        std::fs::write(root.join(PLUGIN_JSON), plugin).unwrap();
        if let Some(m) = market {
            std::fs::create_dir_all(root.join(".claude-plugin")).unwrap();
            std::fs::write(root.join(MARKETPLACE_JSON), m).unwrap();
        }
        dir
    }

    const INHERITS: &str =
        "version.workspace = true\nedition.workspace = true\nrust-version.workspace = true\npublish.workspace = true\n";

    #[test]
    fn manifests_check_passes_when_in_sync() {
        let dir = fixture(
            INHERITS,
            "{\"name\":\"caster\",\"version\":\"0.2.0\"}\n",
            Some("{\"plugins\":[{\"name\":\"caster\",\"version\":\"0.2.0\"}]}\n"),
        );
        let root = dir.path();
        assert_eq!(workspace_version(root).unwrap(), "0.2.0");
        assert!(member_findings(root).unwrap().is_empty());
        assert!(lock_findings(root, "0.2.0").unwrap().is_empty());
        let st = json_state(root, "0.2.0").unwrap();
        assert!(st.findings.is_empty());
        assert_eq!(st.absent, [APP_TAURI_CONF, APP_PACKAGE_JSON], "no app in the fixture");
        assert!(
            app_cargo_findings(root, "0.2.0").unwrap().is_empty(),
            "no app, nothing to check"
        );
    }

    #[test]
    fn manifests_keep_the_app_version_in_sync() {
        let dir = fixture(
            INHERITS,
            "{\"name\":\"caster\",\"version\":\"0.2.0\"}\n",
            Some("{\"plugins\":[{\"name\":\"caster\",\"version\":\"0.2.0\"}]}\n"),
        );
        let root = dir.path();
        std::fs::create_dir_all(root.join("crates/caster-app")).unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(
            root.join(APP_CARGO_TOML),
            "[package]\nname = \"caster-app\"\nversion.workspace = true\n[workspace.package]\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let tauri = "{\n  \"productName\": \"caster\",\n  \"version\": \"0.1.0\",\n  \"app\": {}\n}\n";
        std::fs::write(root.join(APP_TAURI_CONF), tauri).unwrap();
        let pkg = "{\n  \"name\": \"caster-app\",\n  \"version\": \"0.1.0\",\n  \"devDependencies\": { \"vite\": \"8.3.8\" }\n}\n";
        std::fs::write(root.join(APP_PACKAGE_JSON), pkg).unwrap();
        let cargo = app_cargo_findings(root, "0.2.0").unwrap();
        assert_eq!(cargo.len(), 1);
        assert!(
            cargo[0].message.contains("is 0.1.0, the workspace is 0.2.0"),
            "{cargo:?}"
        );
        let st = json_state(root, "0.2.0").unwrap();
        let paths: Vec<&str> = st.findings.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, [APP_TAURI_CONF, APP_PACKAGE_JSON]);
        // The sync rewrites the two JSON versions in place; the Cargo.toml stays a finding.
        assert_eq!(run_at(root, false).unwrap(), ExitCode::from(crate::util::EXIT_FINDINGS));
        assert_eq!(
            std::fs::read_to_string(root.join(APP_TAURI_CONF)).unwrap(),
            tauri.replace("0.1.0", "0.2.0")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(APP_PACKAGE_JSON)).unwrap(),
            pkg.replace("0.1.0", "0.2.0")
        );
        assert!(json_state(root, "0.2.0").unwrap().findings.is_empty());
        // The repository's own app is in sync.
        let ws = crate::util::workspace_root();
        let v = workspace_version(&ws).unwrap();
        assert!(app_cargo_findings(&ws, &v).unwrap().is_empty());
        assert!(json_state(&ws, &v).unwrap().findings.is_empty());
    }

    #[test]
    fn manifests_check_flags_each_drift() {
        let dir = fixture(
            "version = \"0.1.0\"\nedition.workspace = true\n",
            "{\"name\":\"caster\",\"version\":\"0.1.0\"}\n",
            None,
        );
        let root = dir.path();
        let m = member_findings(root).unwrap();
        assert_eq!(m.len(), 3, "{m:?}");
        assert!(m.iter().any(|f| f.message.starts_with("package.version")));
        assert!(
            lock_findings(root, "0.3.0").unwrap()[0]
                .message
                .contains("caster-a is 0.2.0")
        );
        let st = json_state(root, "0.2.0").unwrap();
        assert_eq!(st.absent, vec![MARKETPLACE_JSON, APP_TAURI_CONF, APP_PACKAGE_JSON]);
        assert_eq!(st.findings.len(), 1);
        assert!(st.findings[0].message.contains("is 0.1.0, the workspace is 0.2.0"));
    }

    #[test]
    fn manifests_sync_rewrites_only_the_version_string() {
        let plugin = "{\n  \"name\": \"caster\",\n  \"version\": \"0.1.0\",\n  \"author\": { \"name\": \"x\" }\n}\n";
        let market = "{\"name\":\"m\",\"version\":\"9.9.9\",\"plugins\":[\n  {\"name\":\"other\",\"version\":\"0.1.0\"},\n  \
                      {\"name\":\"caster\",\"source\":\"./plugin\",\"version\":\"0.1.0\"}]}\n";
        let dir = fixture(INHERITS, plugin, Some(market));
        let root = dir.path();
        assert_eq!(run_at(root, false).unwrap(), ExitCode::SUCCESS);
        assert_eq!(
            std::fs::read_to_string(root.join(PLUGIN_JSON)).unwrap(),
            plugin.replace("0.1.0", "0.2.0")
        );
        let m = std::fs::read_to_string(root.join(MARKETPLACE_JSON)).unwrap();
        assert_eq!(
            m,
            market.replace(
                "\"source\":\"./plugin\",\"version\":\"0.1.0\"",
                "\"source\":\"./plugin\",\"version\":\"0.2.0\""
            )
        );
        assert!(json_state(root, "0.2.0").unwrap().findings.is_empty());
    }
}
