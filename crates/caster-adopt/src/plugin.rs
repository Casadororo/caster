//! The Claude Code plugin embedded in the binary, and its materialisation as a local marketplace
//! (architecture §10.1).
//!
//! `setup --plugin local` writes the embedded `plugin/` tree to `<data_local_dir>/caster/marketplace/plugin/` with
//! a generated `.claude-plugin/marketplace.json` named `caster-local`. Materialising rewrites the `command` of
//! `.mcp.json` and of every `hooks.json` entry to the absolute path of the running `caster` binary (§9), and
//! stamps the version `<crate version>+<sha8 of the embedded plugin tree>` into the plugin and marketplace
//! manifests, so a development build with an unchanged crate version still refreshes a stale installed copy.

use caster_contracts::{CasterError, ErrorCode};
use include_dir::{Dir, File, include_dir};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

static PLUGIN: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../plugin");

/// The crate version, which `plugin.json` and `marketplace.json` share (architecture §6.3).
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The plugin's name.
pub const PLUGIN_NAME: &str = "caster";

/// The local marketplace's name.
pub const LOCAL_MARKETPLACE: &str = "caster-local";

/// The repository `--plugin github` installs from, and the name its `marketplace.json` declares.
pub const GITHUB_SOURCE: &str = "Casadororo/caster";
pub const GITHUB_MARKETPLACE: &str = "caster-team";

/// The command the embedded `.mcp.json` and `hooks.json` name, rewritten to an absolute path when materialised.
const BARE_COMMAND: &str = "caster";

/// The embedded plugin's files: `(path under plugin/, bytes)`, sorted by path, with `/` separators.
pub fn plugin_files() -> Vec<(String, &'static [u8])> {
    let mut files = Vec::new();
    collect(&PLUGIN, &mut files);
    let mut out: Vec<(String, &'static [u8])> = files
        .into_iter()
        .filter_map(|f| Some((f.path().to_str()?.replace('\\', "/"), f.contents())))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn collect(dir: &'static Dir<'static>, out: &mut Vec<&'static File<'static>>) {
    out.extend(dir.files());
    for d in dir.dirs() {
        collect(d, out);
    }
}

/// The sha8 of the embedded plugin tree: sha256 over every file's path and bytes, in path order, each as
/// `<path> NUL <length> NUL <bytes>`. The tree is checked out with LF endings on every OS (`.gitattributes`),
/// so the hash is the same on every build of the same sources.
pub fn plugin_tree_hash() -> String {
    tree_hash(plugin_files().iter().map(|(p, b)| (p.as_str(), *b)))
}

fn tree_hash<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>) -> String {
    let mut h = Sha256::new();
    for (path, bytes) in files {
        h.update(path.as_bytes());
        h.update([0u8]);
        h.update(bytes.len().to_string().as_bytes());
        h.update([0u8]);
        h.update(bytes);
    }
    hex::encode(h.finalize())[..8].to_string()
}

/// The version of the materialised plugin: `<crate version>+<tree sha8>`.
pub fn plugin_version() -> String {
    format!("{CRATE_VERSION}+{}", plugin_tree_hash())
}

/// `<name>@<marketplace>`, the plugin ID `claude plugin install` takes.
pub fn plugin_id(marketplace: &str) -> String {
    format!("{PLUGIN_NAME}@{marketplace}")
}

/// The files of the local marketplace for a binary at `exe`, as `(path under the marketplace dir, bytes)`:
/// `.claude-plugin/marketplace.json` and `plugin/**`, with the absolute command paths and the tree-hash version.
pub fn materialise(exe: &Path) -> Result<Vec<(String, Vec<u8>)>, CasterError> {
    let exe = exe.to_string_lossy().into_owned();
    if exe.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::Internal,
            "the path of the caster binary is unknown",
        ));
    }
    let version = plugin_version();
    let mut manifest: Option<Value> = None;
    let mut out = Vec::new();
    for (path, bytes) in plugin_files() {
        let rewritten = match path.as_str() {
            ".claude-plugin/plugin.json" => {
                let mut v = parse(&path, bytes)?;
                v["version"] = json!(version);
                manifest = Some(v.clone());
                Some(pretty(&v))
            }
            ".mcp.json" => {
                let mut v = parse(&path, bytes)?;
                if let Some(servers) = v.get_mut("mcpServers").and_then(Value::as_object_mut) {
                    for server in servers.values_mut() {
                        absolutise(server, &exe);
                    }
                }
                Some(pretty(&v))
            }
            "hooks/hooks.json" => {
                let mut v = parse(&path, bytes)?;
                if let Some(events) = v.get_mut("hooks").and_then(Value::as_object_mut) {
                    for groups in events.values_mut().filter_map(Value::as_array_mut) {
                        for group in groups {
                            for entry in group
                                .get_mut("hooks")
                                .and_then(Value::as_array_mut)
                                .into_iter()
                                .flatten()
                            {
                                absolutise(entry, &exe);
                            }
                        }
                    }
                }
                Some(pretty(&v))
            }
            _ => None,
        };
        out.push((format!("plugin/{path}"), rewritten.unwrap_or_else(|| bytes.to_vec())));
    }
    let manifest = manifest.ok_or_else(|| {
        CasterError::new(
            ErrorCode::Internal,
            "the embedded plugin has no .claude-plugin/plugin.json",
        )
    })?;
    out.push((
        ".claude-plugin/marketplace.json".into(),
        pretty(&marketplace_manifest(&manifest, &version)),
    ));
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// The generated `marketplace.json` of the local marketplace.
fn marketplace_manifest(plugin: &Value, version: &str) -> Value {
    let owner = plugin
        .get("author")
        .filter(|a| a.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"name": PLUGIN_NAME}));
    let description = plugin.get("description").and_then(Value::as_str).unwrap_or("caster");
    let mut entry = Map::new();
    entry.insert("name".into(), json!(PLUGIN_NAME));
    entry.insert("source".into(), json!("./plugin"));
    entry.insert("version".into(), json!(version));
    entry.insert("category".into(), json!("development"));
    entry.insert("description".into(), json!(description));
    json!({
        "name": LOCAL_MARKETPLACE,
        "description": "The caster plugin embedded in this caster binary, as a local marketplace.",
        "owner": owner,
        "plugins": [Value::Object(entry)],
    })
}

/// Sets an entry's `command` to the binary's absolute path when it names the bare `caster`.
fn absolutise(entry: &mut Value, exe: &str) {
    if entry.get("command").and_then(Value::as_str) == Some(BARE_COMMAND) {
        entry["command"] = json!(exe);
    }
}

fn parse(path: &str, bytes: &[u8]) -> Result<Value, CasterError> {
    serde_json::from_slice(bytes)
        .map_err(|_| CasterError::new(ErrorCode::Internal, format!("the embedded plugin's {path} is not JSON")))
}

/// Pretty JSON with two-space indentation and a final newline.
fn pretty(v: &Value) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(v).unwrap_or_default();
    out.push(b'\n');
    out
}

/// The command the materialised `.mcp.json` in a marketplace dir names, if any: `setup` compares it with the
/// running binary to notice a moved binary, which the version alone does not show.
pub(crate) fn materialised_command(marketplace: &Path) -> Option<String> {
    let bytes = std::fs::read(marketplace.join("plugin").join(".mcp.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    v.get("mcpServers")?
        .as_object()?
        .values()
        .find_map(|s| s.get("command").and_then(Value::as_str).map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_tree_hash_is_stable_and_content_sensitive() {
        let a = tree_hash([("a.md", b"one".as_slice()), ("b.md", b"two".as_slice())].into_iter());
        let b = tree_hash([("a.md", b"one".as_slice()), ("b.md", b"two".as_slice())].into_iter());
        let c = tree_hash([("a.md", b"one".as_slice()), ("b.md", b"twO".as_slice())].into_iter());
        let d = tree_hash([("a.mdb", b"".as_slice()), (".md", b"two".as_slice())].into_iter());
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d, "path and content boundaries are part of the hash");
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn adopt_embedded_plugin_has_its_manifests() {
        let files = plugin_files();
        let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        for needed in [".claude-plugin/plugin.json", ".mcp.json", "hooks/hooks.json"] {
            assert!(names.contains(&needed), "{needed} is embedded");
        }
        assert!(names.iter().any(|n| n.starts_with("skills/")));
        assert!(names.iter().any(|n| n.starts_with("agents/")));
        let manifest: Value =
            serde_json::from_slice(files.iter().find(|(p, _)| p == ".claude-plugin/plugin.json").unwrap().1).unwrap();
        assert_eq!(manifest["name"], PLUGIN_NAME);
        assert_eq!(
            manifest["version"], CRATE_VERSION,
            "plugin.json carries the crate version"
        );
        assert!(plugin_version().starts_with(&format!("{CRATE_VERSION}+")));
    }

    #[test]
    fn adopt_materialise_rewrites_commands_and_versions() {
        let exe = Path::new("/opt/caster/bin/caster");
        let files = materialise(exe).unwrap();
        let get = |name: &str| -> Value {
            serde_json::from_slice(&files.iter().find(|(p, _)| p == name).unwrap().1).unwrap()
        };
        let market = get(".claude-plugin/marketplace.json");
        assert_eq!(market["name"], LOCAL_MARKETPLACE);
        assert_eq!(market["plugins"][0]["name"], PLUGIN_NAME);
        assert_eq!(market["plugins"][0]["source"], "./plugin");
        assert_eq!(market["plugins"][0]["version"], plugin_version());
        assert_eq!(get("plugin/.claude-plugin/plugin.json")["version"], plugin_version());
        let mcp = get("plugin/.mcp.json");
        for server in mcp["mcpServers"].as_object().unwrap().values() {
            assert_eq!(server["command"], "/opt/caster/bin/caster");
        }
        let hooks = get("plugin/hooks/hooks.json");
        let mut n = 0;
        for groups in hooks["hooks"].as_object().unwrap().values() {
            for group in groups.as_array().unwrap() {
                for entry in group["hooks"].as_array().unwrap() {
                    assert_eq!(entry["command"], "/opt/caster/bin/caster");
                    n += 1;
                }
            }
        }
        assert!(n > 5, "every hook entry is rewritten ({n})");
        let embedded = plugin_files().len();
        assert_eq!(
            files.len(),
            embedded + 1,
            "the plugin tree plus the marketplace manifest"
        );
        let unchanged = files
            .iter()
            .find(|(p, _)| p.starts_with("plugin/skills/"))
            .expect("a skill");
        let original = plugin_files()
            .into_iter()
            .find(|(p, _)| format!("plugin/{p}") == unchanged.0)
            .unwrap();
        assert_eq!(unchanged.1, original.1, "other files are copied byte for byte");
    }
}
