//! PLG, MCP, HK and the plugin half of AGT: the caster plugin as Claude Code lists it (through
//! `ctx.providers.plugins`), and the plugin files `caster setup` materialised in caster's data dir.
//!
//! Nothing here reads the Claude home: an installed plugin's own copy lives there, so the files checked are the
//! materialised ones under `<data_local_dir>/caster/marketplace/`, which `setup` writes and installs from.

use super::{Shared, capped, fail, pass, skip, warn};
use crate::site::{self, LocalPlugin};
use caster_contracts::adopt::CheckResult;
use caster_op::Ctx;
use gray_matter::Matter;
use gray_matter::engine::YAML;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The binary's version; the plugin's must equal it (architecture §6.3).
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The agent types of architecture §10.3, invoked as `caster:<name>`.
pub(crate) const AGENTS: &[&str] = &[
    "lane",
    "reviewer",
    "fixer",
    "brief-writer",
    "merger",
    "scribe",
    "digest",
];

const SETUP: &str = "caster setup --yes";

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/plugin_files.rs"));
}

/// The binary's embedded plugin tree hash, the `+<sha8>` of the local marketplace version (architecture §10.1):
/// sha256 over every file of `plugin/` in path order, each as `<path> NUL <length> NUL <bytes>`, cut to 8 hex
/// digits. `None` when the build embedded no plugin file.
// CR: caster-op::Ctx::plugin_tree — the hash is caster-adopt's `plugin_tree_hash()` (it embeds plugin/ for
// setup), which this tier-3 crate cannot call. Until the caster lib passes it through the context, this shim
// embeds the same tree and hashes it the same way; both crates build from one `plugin/` in one build.
// The request is filed in A7's final report (`Open:`). Until it lands, integration owes the cross-check
// `caster version` `plugin_tree` == `caster_adopt::plugin_tree_hash()`, and both crates pin the reference vector
// of `doctor_tree_hash_frames_each_file`. When it lands, delete this shim, `embedded`, `tree_hash`, its two
// tests and the `plugin_files` part of build.rs, and read the context's value here.
pub(crate) fn binary_plugin_tree(_ctx: &Ctx) -> Option<String> {
    static TREE: LazyLock<Option<String>> = LazyLock::new(|| tree_hash(embedded::PLUGIN_FILES));
    TREE.clone()
}

/// The tree hash of `(path, bytes)` files given in path order.
fn tree_hash(files: &[(&str, &[u8])]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let mut buf: Vec<u8> = Vec::with_capacity(files.iter().map(|(p, b)| p.len() + b.len() + 24).sum());
    for (path, bytes) in files {
        buf.extend_from_slice(path.as_bytes());
        buf.push(0);
        buf.extend_from_slice(bytes.len().to_string().as_bytes());
        buf.push(0);
        buf.extend_from_slice(bytes);
    }
    Some(caster_io::fsx::sha256_hex(&buf)[..8].to_string())
}

/// The materialised plugin, if `caster setup --plugin local` wrote one.
fn local(sh: &Shared) -> Option<LocalPlugin> {
    site::local_plugin(&sh.machine.data_dir()?)
}

/// PLG001: the caster plugin is installed and enabled, so its hooks, agents and MCP server are active.
pub(crate) fn installed(ctx: &Ctx, sh: &Shared) -> CheckResult {
    match sh.caster_plugin(ctx) {
        Err(e) if !ctx.caps.read_claude_data => skip(site::brief_error(&e)),
        Err(e) => warn(
            "the Claude Code plugins could not be listed",
            vec![site::brief_error(&e)],
            "install Claude Code, then caster setup --yes",
        ),
        Ok(None) => warn(
            "the caster plugin is not installed: its hooks, agents and MCP tools are inactive",
            Vec::new(),
            SETUP,
        ),
        Ok(Some(p)) if !p.enabled => warn(
            "the caster plugin is installed but disabled: its hooks, agents and MCP tools are inactive",
            vec![format!("{}@{} {}", p.name, p.marketplace, p.version)],
            SETUP,
        ),
        Ok(Some(p)) => pass(format!(
            "{}@{} {} is installed and enabled",
            p.name, p.marketplace, p.version
        )),
    }
}

/// `0.1.0+abcd1234` as (`0.1.0`, `abcd1234`).
fn split_version(v: &str) -> (&str, Option<&str>) {
    match v.trim().split_once('+') {
        Some((base, hash)) => (base, Some(hash)),
        None => (v.trim(), None),
    }
}

/// PLG002: the installed plugin's version (and tree hash) is the binary's, and the installed copy is the one
/// `setup` materialised.
pub(crate) fn version(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let p = match sh.caster_plugin(ctx) {
        Ok(Some(p)) => p,
        Ok(None) => return skip("the caster plugin is not installed (see PLG001)"),
        Err(e) => return skip(site::brief_error(&e)),
    };
    let (base, hash) = split_version(&p.version);
    let mut evidence = vec![format!("installed {}", p.version), format!("caster {VERSION}")];
    if base != VERSION {
        return fail(
            format!("the installed plugin is {}, this caster is {VERSION}", p.version),
            evidence,
            SETUP,
        );
    }
    if let (Some(want), Some(have)) = (binary_plugin_tree(ctx), hash)
        && want != have
    {
        evidence.push(format!("binary plugin tree {want}"));
        return fail(
            "the installed plugin's tree hash differs from the plugin embedded in this caster",
            evidence,
            SETUP,
        );
    }
    if let Some(m) = local(sh)
        && let Some(mv) = &m.version
        && p.marketplace.ends_with("local")
        && mv.trim() != p.version.trim()
    {
        evidence.push(format!("materialised {mv}"));
        return fail(
            "the installed plugin is not the copy caster setup materialised",
            evidence,
            SETUP,
        );
    }
    pass(format!("the installed plugin {} matches caster {VERSION}", p.version))
}

/// The commands a JSON file names: every `command` string under `pointer`'s objects, recursively.
fn commands(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(c)) = m.get("command")
                && !out.contains(c)
            {
                out.push(c.clone());
            }
            for x in m.values() {
                commands(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| commands(x, out)),
        _ => {}
    }
}

/// The commands of one plugin file, or why they could not be read.
fn file_commands(dir: &Path, rel: &[&str]) -> Result<Vec<String>, String> {
    let p = rel.iter().fold(dir.to_path_buf(), |p, s| p.join(s));
    let text = std::fs::read_to_string(&p).map_err(|_| format!("{} is missing", site::shown(&p)))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| format!("{} is not valid JSON", site::shown(&p)))?;
    let mut out = Vec::new();
    commands(&v, &mut out);
    Ok(out)
}

/// Resolves each command; the unresolved ones as evidence lines.
fn unresolved(ctx: &Ctx, cmds: &[String], windows: bool) -> (Vec<String>, Vec<String>) {
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for c in cmds {
        match site::resolve_command(&ctx.env, c, windows) {
            Some(p) => ok.push(format!("{c} -> {}", site::shown(&p))),
            None => bad.push(format!(
                "{c}: not found{}",
                if windows { " (needs a .exe)" } else { "" }
            )),
        }
    }
    (ok, bad)
}

/// The commands to check in one plugin file: the materialised copy's, else the bare `caster` the repository's
/// plugin names (installed from GitHub, its copy is in the Claude home, which only caster-claude reads).
fn plugin_commands(ctx: &Ctx, sh: &Shared, rel: &[&str]) -> Result<(Vec<String>, String), Box<CheckResult>> {
    if let Some(m) = local(sh) {
        return match file_commands(&m.dir, rel) {
            Ok(c) if c.is_empty() => Err(Box::new(fail(
                format!("the materialised plugin's {} names no command", rel.join("/")),
                vec![site::shown(&m.dir)],
                SETUP,
            ))),
            Ok(c) => Ok((c, format!("materialised plugin {}", site::shown(&m.dir)))),
            Err(e) => Err(Box::new(fail(
                format!("the materialised plugin's {} cannot be read", rel.join("/")),
                vec![e],
                SETUP,
            ))),
        };
    }
    match sh.caster_plugin(ctx) {
        Ok(Some(_)) => Ok((vec!["caster".to_string()], "the plugin's command `caster`".to_string())),
        Ok(None) => Err(Box::new(skip("the caster plugin is not installed (see PLG001)"))),
        Err(e) => Err(Box::new(skip(site::brief_error(&e)))),
    }
}

/// MCP001: the MCP server's command resolves (architecture §9; V1: on Windows, a real executable).
pub(crate) fn mcp_command(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let windows = sh.machine.windows();
    let (cmds, from) = match plugin_commands(ctx, sh, &[".mcp.json"]) {
        Ok(x) => x,
        Err(r) => return *r,
    };
    let (ok, bad) = unresolved(ctx, &cmds, windows);
    if bad.is_empty() {
        return pass(format!("the MCP server command resolves ({})", ok.join(", ")));
    }
    let mut evidence = bad;
    evidence.push(format!("from {from}"));
    fail(
        "the MCP server command does not resolve: the MCP tools fail to start",
        evidence,
        SETUP,
    )
}

/// HK001: every hook command resolves. A PreToolUse command that cannot start blocks the tool call (V16).
pub(crate) fn hook_commands(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let windows = sh.machine.windows();
    let (cmds, from) = match plugin_commands(ctx, sh, &["hooks", "hooks.json"]) {
        Ok(x) => x,
        Err(r) => return *r,
    };
    let (ok, bad) = unresolved(ctx, &cmds, windows);
    if bad.is_empty() {
        return pass(format!("every hook command resolves ({})", ok.join(", ")));
    }
    let mut evidence = bad;
    evidence.push(format!("from {from}"));
    fail(
        "a hook command does not resolve: guarded tool calls are blocked and the other hooks do not run",
        evidence,
        SETUP,
    )
}

/// AGT001: Claude Code validates the materialised plugin.
pub(crate) fn validates(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let Some(m) = local(sh) else {
        return skip("no plugin materialised by caster setup --plugin local");
    };
    if !ctx.caps.read_claude_data {
        return skip("Claude Code is not reachable here (sandbox or executor clone)");
    }
    match ctx.providers.plugins.validate(&m.dir) {
        Ok(findings) if findings.is_empty() => pass(format!("the plugin validates ({})", site::shown(&m.dir))),
        Ok(findings) => fail(
            "Claude Code does not validate the materialised plugin",
            capped(findings, 10),
            SETUP,
        ),
        Err(e) => warn(
            "the plugin could not be validated",
            vec![site::brief_error(&e)],
            "install Claude Code, then caster doctor --check AGT001",
        ),
    }
}

/// The problems of one agent file: frontmatter that does not parse, or lacks `name` (equal to the file stem),
/// `description` or `tools`.
fn agent_problems(p: &Path, name: &str) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(p) else {
        return vec![format!("{name}: missing")];
    };
    let parsed = match Matter::<YAML>::new().parse::<Value>(&text) {
        Ok(x) => x,
        Err(_) => return vec![format!("{name}: the frontmatter does not parse")],
    };
    let Some(Value::Object(fm)) = parsed.data else {
        return vec![format!("{name}: no frontmatter")];
    };
    let text_of = |k: &str| fm.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("");
    let mut out = Vec::new();
    if text_of("name") != name {
        out.push(format!("{name}: frontmatter name is {:?}", text_of("name")));
    }
    if text_of("description").is_empty() {
        out.push(format!("{name}: no description"));
    }
    if !matches!(fm.get("tools"), Some(Value::String(_)) | Some(Value::Array(_))) {
        out.push(format!("{name}: no tools"));
    }
    if parsed.content.trim().is_empty() {
        out.push(format!("{name}: empty body"));
    }
    out
}

/// AGT002: the agent types load: each of the seven agents is present with well-formed frontmatter.
pub(crate) fn agent_types(_ctx: &Ctx, sh: &Shared) -> CheckResult {
    let Some(m) = local(sh) else {
        return skip("no plugin materialised by caster setup --plugin local");
    };
    let dir: PathBuf = m.dir.join("agents");
    let mut problems = Vec::new();
    for name in AGENTS {
        problems.extend(agent_problems(&dir.join(format!("{name}.md")), name));
    }
    if problems.is_empty() {
        return pass(format!("the {} agent types load", AGENTS.len()));
    }
    problems.push("until fixed, `caster lane plan <ID> --inline` gives a prompt for a general-purpose agent".into());
    fail("a caster agent type does not load", problems, SETUP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_tree_hash_frames_each_file() {
        // The reference vector of the architecture §10.1 framing, recomputed outside Rust. caster-adopt's
        // `tree_hash` frames files the same way, so it must give this value for the same files.
        let files: &[(&str, &[u8])] = &[("a.md", b"one"), ("b.md", b"two")];
        assert_eq!(tree_hash(files).as_deref(), Some("99e00b02"));
        let moved: &[(&str, &[u8])] = &[("a.mdb", b""), (".md", b"two")];
        assert_ne!(tree_hash(files), tree_hash(moved));
        assert_eq!(tree_hash(&[]), None);
    }

    #[test]
    fn doctor_embedded_plugin_is_the_whole_tree() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin");
        let mut on_disk: Vec<(String, Vec<u8>)> = walkdir::WalkDir::new(&root)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| {
                let rel = e
                    .path()
                    .strip_prefix(&root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                (rel, std::fs::read(e.path()).unwrap())
            })
            .collect();
        on_disk.sort_by(|a, b| a.0.cmp(&b.0));
        let embedded: Vec<(String, Vec<u8>)> = embedded::PLUGIN_FILES
            .iter()
            .map(|(p, b)| ((*p).to_string(), b.to_vec()))
            .collect();
        assert_eq!(embedded, on_disk);
        assert!(embedded.iter().any(|(p, _)| p == ".claude-plugin/plugin.json"));
        let tree = binary_plugin_tree(&caster_op::fakes::ctx(Path::new("."))).expect("a plugin tree");
        assert!(tree.len() == 8 && tree.chars().all(|c| c.is_ascii_hexdigit()), "{tree}");
    }

    #[test]
    fn doctor_split_version_reads_the_tree_hash() {
        assert_eq!(split_version("0.1.0+abcd1234"), ("0.1.0", Some("abcd1234")));
        assert_eq!(split_version("0.1.0"), ("0.1.0", None));
    }

    #[test]
    fn doctor_commands_collects_every_command_once() {
        let v: Value = serde_json::json!({"hooks": {"A": [{"hooks": [{"command": "x"}, {"command": "y"}]}],
            "B": [{"hooks": [{"command": "x"}]}]}});
        let mut out = Vec::new();
        commands(&v, &mut out);
        assert_eq!(out, vec!["x", "y"]);
    }
}
