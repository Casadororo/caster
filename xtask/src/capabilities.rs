//! `xtask capabilities`: the capability rules of architecture §2, checked on the manifests and the sources.
//!
//! | Rule | What it checks |
//! |---|---|
//! | CAP001 | the crate tiers: dependencies only point down; tier-3 crates never depend on each other |
//! | CAP002 | network clients: `ureq` only in caster-claude; no other HTTP client crate |
//! | CAP003 | no async runtime anywhere, in the manifests or in `Cargo.lock` |
//! | CAP004 | terminal UI dependencies are not used |
//! | CAP005 | environment reads (`std::env::var` and friends) only where §2 allows them |
//! | CAP006 | only caster-claude reads the Claude home or spawns `claude` |
//! | CAP007 | every HTTP client is built with `max_redirects(0)` and an `https_only` setting |
//! | CAP008 | no outbound contact (R-SEND-01): no raw sockets, notifications or keystroke injection |
//! | CAP009 | a crate embedding files with `include_dir!` has a `build.rs` with `rerun-if-changed` |
//! | CAP011 | the desktop app's confinement (docs/design/app.md §4.8): each sensitive API only in its one file |
//!
//! Exceptions are listed in this file with their reason. A file exemption whose file no longer reads the
//! environment is reported as unused (a note, not a finding).

use crate::util::{Finding, fail, report, root_or_default};
use crate::workspace::{DepKind, Member, Source, members, source};
use anyhow::Result;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct CapabilitiesArgs {
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// The tier of each workspace crate (architecture §2).
pub const TIERS: &[(&str, u8)] = &[
    ("caster-contracts", 0),
    ("caster-policy", 0),
    ("caster-op", 1),
    ("caster-core", 2),
    ("caster-io", 2),
    ("caster-formats", 2),
    ("caster-templates", 2),
    ("caster-testkit", 2),
    ("caster-claude", 2),
    ("caster-state", 3),
    ("caster-flow", 3),
    ("caster-merge", 3),
    ("caster-adopt", 3),
    ("caster-doctor", 3),
    ("caster-hooks", 3),
    ("caster-cli", 3),
    ("caster-mcp", 3),
    ("caster", 4),
    // The engine: the `caster` lib's ops in a loop (docs/design/engine.md §2).
    ("caster-engine", 4),
    // The desktop app: its own cargo workspace, outside the root one (docs/design/app.md §3.1).
    ("caster-app", 4),
    ("xtask", 4),
];

/// Crates whose normal dependencies on caster crates are narrower than their tier allows (architecture §2).
const NARROW: &[(&str, &[&str])] = &[
    ("caster-contracts", &[]),
    ("caster-policy", &[]),
    ("caster-claude", &["caster-contracts", "caster-op"]),
    ("caster-testkit", &["caster-contracts", "caster-op"]),
    ("caster-cli", &["caster-contracts", "caster-op"]),
    ("caster-mcp", &["caster-contracts", "caster-op"]),
];

/// The crates that may use the network (through `ureq`).
const NETWORK_CRATES: &[(&str, &str)] = &[("caster-claude", "")];

/// HTTP client crates other than `ureq`, refused everywhere.
const OTHER_HTTP_CLIENTS: &[&str] = &[
    "reqwest",
    "hyper",
    "isahc",
    "curl",
    "attohttpc",
    "minreq",
    "surf",
    "ehttp",
];

/// Async runtimes, refused everywhere (sync I/O only).
const ASYNC_RUNTIMES: &[&str] = &[
    "tokio",
    "async-std",
    "smol",
    "async-executor",
    "futures-executor",
    "async-global-executor",
];

/// Terminal UI crates, refused everywhere.
const TUI_CRATES: &[&str] = &["ratatui", "portable-pty", "vt100"];

/// Where an environment read is allowed: whole crates (`*`) or one file of a crate, with the reason.
const ENV_ALLOWED: &[(&str, &str, &str)] = &[
    ("caster", "*", "captures EnvFacts once for every op"),
    ("xtask", "*", "dev tool"),
    ("caster-testkit", "*", "dev only"),
    ("caster-op", "src/env.rs", "EnvFacts::detect"),
    (
        "caster-io",
        "src/proc.rs",
        "EnvPolicy::Clear passes kept variables through unread (CR from slice F2)",
    ),
    (
        "caster-app",
        "tests/real_cli.rs",
        "the real-CLI test reads CASTER_TEST_CLI, the CLI under test (D9, docs/design/app.md §11.7)",
    ),
];

/// The environment readers architecture §2 names. The other [`ENV_ALLOWED`] entries are requests from a slice,
/// and [`notes`] reports each one once its file stops reading the environment.
const ENV_BY_ARCHITECTURE: &[&str] = &["caster", "xtask", "caster-testkit", "caster-op"];

/// Crates allowed to read Claude Code data or spawn `claude`.
const CLAUDE_ALLOWED: &[(&str, &str)] = &[
    ("caster-claude", "the Claude Code provider"),
    ("xtask", "dev tool (`xtask real`)"),
];

/// Crates whose HTTP client predates the pinned-client rule, with the reason.
const HTTP_CONFIG_EXEMPT: &[(&str, &str)] = &[];

/// Crates exempt from the outbound check: dev-only crates (the canary server listens on loopback).
const OUTBOUND_EXEMPT: &[&str] = &["caster-testkit", "xtask"];

/// Shipped files, by crate and crate-relative path, where CAP008's notification and keystroke program names appear as
/// programs the policy denies an agent (its list of launchers that start a command outside the agent's processes),
/// never as a call. In these files only, a line that is a bare string-list entry (`"name",`) is not a notification
/// finding; every other line, and every raw socket, input API or process start, is still checked. An entry that no
/// longer exempts any line fails `notify_names_denied_entries_are_used`.
const NOTIFY_NAMES_DENIED: &[(&str, &str)] = &[("caster-policy", "src/engine.rs")];

/// CAP008's desktop notification and keystroke injection names.
fn notify_pattern() -> Regex {
    Regex::new(
        r#"(?i)"(notify-send|osascript|terminal-notifier|msg\.exe|xdotool|ydotool|wtype)"|send-keys|sendkeys|burnttoast|wscript\.shell|toastnotification|display notification"#,
    )
    .expect("notify pattern")
}

/// A line that is only one string-list entry, as in a list of program names.
fn bare_entry_pattern() -> Regex {
    Regex::new(r#"^\s*"[A-Za-z0-9._+-]+",?\s*$"#).expect("bare entry pattern")
}

/// The shipped files that may start a process (`Command::new`), by crate and crate-relative path. Any other file
/// that starts one is a CAP008 finding: a new spawn is where a notification, a session write or a network call
/// would hide, so each one is reviewed and listed here.
const SPAWN_ALLOWED: &[(&str, &str)] = &[
    ("caster", "src/app.rs"),
    ("caster-app", "src/adopt.rs"),
    ("caster-app", "src/shell.rs"),
    ("caster-claude", "src/cli.rs"),
    ("caster-claude", "src/proc.rs"),
    ("caster-claude", "src/quota.rs"),
    ("caster-core", "src/config.rs"),
    ("caster-engine", "src/awake.rs"),
    ("caster-engine", "src/jobs.rs"),
    ("caster-io", "src/gatelog.rs"),
    ("caster-io", "src/gitx.rs"),
    ("caster-io", "src/proc.rs"),
    ("caster-op", "src/fakes.rs"),
    ("caster-state", "src/paths.rs"),
];

/// The desktop app crate, checked as an extra member (it is a cargo workspace of its own, docs/design/app.md §3.1).
pub const APP_CRATE: &str = "caster-app";

/// CAP011: where the desktop app may use each sensitive API (docs/design/app.md §4.8), by crate-relative file, with
/// what the pattern finds. Only the smoke sampler's direct Win32 memory read and the launcher's Recycle Bin call
/// (`SHFileOperationW`, docs/design/app.md §11.4) need scoped unsafe code.
const APP_CONFINED: &[(&str, &[&str], &str)] = &[
    (
        r"\bCommand::new\s*\(|\bproc::(run|spawn|output|status)\s*\(",
        &["src/version.rs", "src/adopt.rs", "src/shell.rs"],
        "a process started outside src/version.rs, src/adopt.rs and src/shell.rs (Explorer, §11.4)",
    ),
    (
        r"\bSHFileOperation[AW]?\b|\bIFileOperation\b|\bFO_DELETE\b|\bremove_dir_all\s*\(",
        &["src/shell.rs"],
        "a folder deleted outside src/shell.rs: the launcher's Delete goes to the Recycle Bin only (§11.4)",
    ),
    (
        r"\b(?:blocking_)?pick_(?:folders?|files?)\b|\bFileDialogBuilder\b",
        &["src/confirm.rs"],
        "a folder picker outside src/confirm.rs (§10.4)",
    ),
    (
        r"\bWebviewWindowBuilder\b",
        &["src/window.rs"],
        "a window built outside src/window.rs (window::open_main, §3.2)",
    ),
    (
        r"\bopen_devtools\b",
        &["src/window.rs"],
        "DevTools opened outside src/window.rs (the setting-checked devtools_open command, §5)",
    ),
    (
        r"\bdirs::|\bPathResolver\b|\bBaseDirectory\b|\bapp_data_dir\b|\.path\(\)\s*\.\s*(app_|local_|data_|config_|cache_|home_|resolve)",
        &["src/paths.rs"],
        "a data location resolved outside src/paths.rs (§3.11)",
    ),
    (
        r"(?i)clipboard",
        &["src/send.rs"],
        "the clipboard used outside src/send.rs (§3.9)",
    ),
    (
        r"\bopen_terminal\b",
        &["src/send.rs", "src/commands.rs"],
        "a terminal opened outside src/send.rs and its command (§3.9)",
    ),
    (
        r"\bopen_console\b",
        &["src/console.rs"],
        "a general console opened outside src/console.rs (§10.7)",
    ),
    (
        r#"--bg|--print|"-p"|--resume|--continue|\brespawn\b"#,
        &[],
        "a Claude session-control flag in the app's shipped sources (§10.7)",
    ),
    (
        r"(?i)\bnotification\b|tauri_plugin_notification",
        &["src/notify.rs"],
        "a notification outside src/notify.rs (§4.7)",
    ),
    (
        r"\bunsafe\s*(\{|fn\b|impl\b|extern\b)",
        &["src/smoke.rs", "src/shell.rs"],
        "unsafe code outside the smoke sampler's direct Win32 memory read and the Recycle Bin call",
    ),
];

/// Files whose `Command::new` builds a clap command, not a process; a process use there is still a finding.
const CLAP_BUILDERS: &[(&str, &str)] = &[
    ("caster-cli", "src/tree.rs"),
    ("caster-mcp", "src/lib.rs"),
    ("caster-op", "src/registry.rs"),
];

fn tier(name: &str) -> Option<u8> {
    TIERS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

fn is_caster_crate(name: &str) -> bool {
    name == "caster" || name.starts_with("caster-") || name == "xtask"
}

fn exempt(entries: &[(&str, &str)], name: &str) -> bool {
    entries.iter().any(|(c, _)| *c == name)
}

/// Every capability finding for the workspace at `root`.
pub fn check(root: &Path) -> Result<Vec<Finding>> {
    let ms = members(root)?;
    let mut f = Vec::new();
    f.extend(tier_findings(&ms));
    f.extend(manifest_findings(&ms));
    f.extend(lock_findings(root)?);
    f.extend(source_findings(root, &ms)?);
    f.extend(outbound_findings(root, &ms)?);
    f.extend(app_findings(root, &ms)?);
    Ok(f)
}

/// CAP011 on the desktop app's shipped sources: each sensitive API only in its file (docs/design/app.md §4.8).
pub fn app_findings(root: &Path, ms: &[Member]) -> Result<Vec<Finding>> {
    let rules: Vec<(Regex, &[&str], &str)> = APP_CONFINED
        .iter()
        .map(|(re, files, what)| (Regex::new(re).expect("app pattern"), *files, *what))
        .collect();
    let mut f = Vec::new();
    for m in ms.iter().filter(|m| m.name == APP_CRATE) {
        for path in shipped_files(m)? {
            let src = source(root, &path, true)?;
            let file = in_crate(m, &src);
            for (n, line) in src.lines.iter().enumerate() {
                for (re, files, what) in &rules {
                    if re.is_match(line) && !files.contains(&file.as_str()) {
                        f.push(Finding::new(&src.rel, n + 1, "CAP011", *what));
                    }
                }
            }
        }
    }
    Ok(f)
}

fn manifest_path(m: &Member) -> String {
    format!("{}/Cargo.toml", m.rel)
}

/// CAP001: tiers.
pub fn tier_findings(ms: &[Member]) -> Vec<Finding> {
    let mut f = Vec::new();
    for m in ms {
        let Some(own) = tier(&m.name) else {
            f.push(Finding::file(
                manifest_path(m),
                "CAP001",
                format!("{} is not in the tier table of architecture §2", m.name),
            ));
            continue;
        };
        for (dep, _) in m.deps(DepKind::Normal) {
            if !is_caster_crate(&dep) {
                continue;
            }
            let ok = match (NARROW.iter().find(|(n, _)| *n == m.name), tier(&dep)) {
                (_, None) => false,
                (Some((_, allowed)), _) => allowed.contains(&dep.as_str()),
                (None, Some(t)) => match own {
                    3 => t < 3 && dep != "caster-testkit",
                    // Tier 4 takes anything below it; the engine, the desktop app and xtask (its acceptance harness
                    // plays the owner in-process, docs/design/acceptance.md §2; never shipped) also take the caster
                    // lib.
                    4 => {
                        (t < 4 && dep != "caster-testkit")
                            || (matches!(m.name.as_str(), "caster-engine" | "caster-app" | "xtask") && dep == "caster")
                    }
                    _ => t < own,
                },
            };
            if !ok {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP001",
                    format!("{} (tier {own}) must not depend on {dep}", m.name),
                ));
            }
        }
        for (dep, _) in m.deps(DepKind::Dev) {
            if !is_caster_crate(&dep) || dep == m.name {
                continue;
            }
            let ok = match tier(&dep) {
                None => false,
                Some(t) => t < own || (dep == "caster-testkit" && own >= 3),
            };
            if !ok {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP001",
                    format!("{} (tier {own}) must not take {dep} as a dev-dependency", m.name),
                ));
            }
        }
    }
    f
}

/// CAP002 to CAP004 on the manifests.
pub fn manifest_findings(ms: &[Member]) -> Vec<Finding> {
    let mut f = Vec::new();
    for m in ms {
        for dep in m.all_dep_names() {
            if dep == "ureq" && !exempt(NETWORK_CRATES, &m.name) {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP002",
                    format!(
                        "{} must not depend on ureq: only caster-claude uses the network",
                        m.name
                    ),
                ));
            }
            if OTHER_HTTP_CLIENTS.contains(&dep.as_str()) {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP002",
                    format!("{dep} is not allowed: ureq in caster-claude is the only HTTP client"),
                ));
            }
            if ASYNC_RUNTIMES.contains(&dep.as_str()) {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP003",
                    format!("{dep} is an async runtime; caster is sync I/O only"),
                ));
            }
            if TUI_CRATES.contains(&dep.as_str()) {
                f.push(Finding::file(
                    manifest_path(m),
                    "CAP004",
                    format!("{dep} is a terminal UI dependency; caster has no terminal UI"),
                ));
            }
        }
    }
    f
}

/// CAP003 on `Cargo.lock`: no async runtime, even transitively.
pub fn lock_findings(root: &Path) -> Result<Vec<Finding>> {
    let Some(text) = crate::util::read_optional(&root.join("Cargo.lock"))? else {
        return Ok(Vec::new());
    };
    let lock: toml::Table = toml::from_str(&text)?;
    let mut f = Vec::new();
    for pkg in lock
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = pkg.get("name").and_then(toml::Value::as_str).unwrap_or_default();
        if ASYNC_RUNTIMES.contains(&name) {
            f.push(Finding::file(
                "Cargo.lock",
                "CAP003",
                format!("{name} is in the dependency graph; caster is sync I/O only"),
            ));
        }
    }
    Ok(f)
}

struct Patterns {
    env: Vec<Regex>,
    claude: Vec<Regex>,
    client_builder: Regex,
    include_dir: Regex,
}

fn patterns() -> Patterns {
    let re = |s: &str| Regex::new(s).expect("capability pattern");
    Patterns {
        env: vec![
            re(r"\benv::(var|vars|var_os|vars_os)\s*\("),
            re(r"\buse\s+std::env::(var|vars|var_os|vars_os)\b"),
            re(r"\buse\s+std::env::\{[^}]*\b(var|vars|var_os|vars_os)\b"),
        ],
        claude: vec![
            re(r#"Command::new\(\s*"claude(\.exe|\.cmd)?"\s*\)"#),
            re(r#"\bwhich(::which)?\(\s*"claude(\.exe|\.cmd)?"\s*\)"#),
            // The Claude home under a user home; a project's own `.claude/` dir is not Claude Code data.
            re(r#"\bhome\w*\b[^;]*\.join\(\s*"\.claude(\.json)?"\s*\)"#),
            re(r#"\.join\(\s*"\.claude\.json"\s*\)"#),
            re(r#""~/\.claude"#),
            re(r#""CLAUDE_CONFIG_DIR""#),
        ],
        client_builder: re(
            r"\b(Agent::config_builder|config::Config::builder|AgentBuilder::new|Agent::new_with_defaults)\b",
        ),
        include_dir: re(r"\binclude_dir!\s*\("),
    }
}

fn allowed_env(crate_name: &str, file_in_crate: &str) -> bool {
    ENV_ALLOWED
        .iter()
        .any(|(c, f, _)| *c == crate_name && (*f == "*" || *f == file_in_crate))
}

fn in_crate(m: &Member, src: &Source) -> String {
    src.rel
        .strip_prefix(&format!("{}/", m.rel))
        .unwrap_or(&src.rel)
        .to_string()
}

/// The member's shipped sources: `src/**/*.rs` without the files of `#[cfg(test)] mod x;` declarations.
fn shipped_files(m: &Member) -> Result<Vec<PathBuf>> {
    let files = m.rust_files(&["src"]);
    let mut test_files = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path)?;
        test_files.extend(test_module_files(path, &crate::util::code_lines(&text)));
    }
    Ok(files.into_iter().filter(|p| !test_files.contains(p)).collect())
}

/// The files a source declares as `#[cfg(test)] mod name;`: `name.rs` or `name/mod.rs`, next to a `lib.rs`,
/// `main.rs` or `mod.rs`, else under the declaring file's own module dir.
pub fn test_module_files(path: &Path, lines: &[String]) -> Vec<PathBuf> {
    let decl = Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;").expect("mod regex");
    let Some(parent) = path.parent() else { return Vec::new() };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = if ["lib", "main", "mod"].contains(&stem.as_str()) {
        parent.to_path_buf()
    } else {
        parent.join(&stem)
    };
    let mut out = Vec::new();
    let mut after_cfg_test = false;
    for line in lines {
        let t = line.trim();
        if t == "#[cfg(test)]" {
            after_cfg_test = true;
            continue;
        }
        if after_cfg_test && let Some(c) = decl.captures(line) {
            out.push(dir.join(format!("{}.rs", &c[1])));
            out.push(dir.join(&c[1]).join("mod.rs"));
        }
        if !t.is_empty() && !t.starts_with("#[") {
            after_cfg_test = false;
        }
    }
    out
}

/// CAP005, CAP006, CAP007 and CAP009 on the sources.
pub fn source_findings(root: &Path, ms: &[Member]) -> Result<Vec<Finding>> {
    let p = patterns();
    let mut f = Vec::new();
    for m in ms {
        // Environment reads: shipped code and tests (a test builds EnvFacts instead); build scripts read
        // cargo's variables by design.
        for path in m.rust_files(&["src", "tests", "benches", "examples"]) {
            let src = source(root, &path, false)?;
            let file = in_crate(m, &src);
            if allowed_env(&m.name, &file) {
                continue;
            }
            for (n, line) in src.lines.iter().enumerate() {
                if p.env.iter().any(|r| r.is_match(line)) {
                    f.push(Finding::new(
                        &src.rel,
                        n + 1,
                        "CAP005",
                        "environment read outside EnvFacts: take it from Ctx.env (EnvFacts) instead",
                    ));
                }
            }
        }
        // Claude Code data and spawns, HTTP client settings, embedded dirs: shipped code only.
        let mut uses_include_dir = false;
        for path in shipped_files(m)? {
            let src = source(root, &path, true)?;
            let claude_ok = exempt(CLAUDE_ALLOWED, &m.name);
            let mut builds_client = 0usize;
            for (n, line) in src.lines.iter().enumerate() {
                if !claude_ok && p.claude.iter().any(|r| r.is_match(line)) {
                    f.push(Finding::new(
                        &src.rel,
                        n + 1,
                        "CAP006",
                        "only caster-claude reads Claude Code data or spawns claude; use the provider traits",
                    ));
                }
                if builds_client == 0 && p.client_builder.is_match(line) {
                    builds_client = n + 1;
                }
                if p.include_dir.is_match(line) {
                    uses_include_dir = true;
                }
            }
            if builds_client > 0 && !exempt(HTTP_CONFIG_EXEMPT, &m.name) {
                let all = src.lines.join("\n");
                if !all.contains(".max_redirects(0)") || !all.contains(".https_only(") {
                    f.push(Finding::new(
                        &src.rel,
                        builds_client,
                        "CAP007",
                        "an HTTP client must be built with .max_redirects(0) and an explicit .https_only(…)",
                    ));
                }
            }
        }
        if uses_include_dir {
            let build = m.dir.join("build.rs");
            let ok = std::fs::read_to_string(&build).is_ok_and(|t| t.contains("rerun-if-changed"));
            if !ok {
                f.push(Finding::file(
                    format!("{}/build.rs", m.rel),
                    "CAP009",
                    "a crate using include_dir! needs a build.rs that prints cargo:rerun-if-changed",
                ));
            }
        }
    }
    Ok(f)
}

/// CAP008, rule R-SEND-01: tools never initiate contact. Shipped code has no raw sockets (the HTTP clients of
/// caster-claude go through `ureq`), no `ureq` outside those crates, and no desktop
/// notification or keystroke injection.
pub fn outbound_findings(root: &Path, ms: &[Member]) -> Result<Vec<Finding>> {
    let re = |s: &str| Regex::new(s).expect("outbound pattern");
    let sockets =
        re(r"\b(TcpStream::connect(_timeout)?|UdpSocket::bind|TcpListener::bind|UnixStream::connect|UnixDatagram)\b");
    let ureq = re(r"\bureq::");
    let notify = notify_pattern();
    let bare_entry = bare_entry_pattern();
    // Input and window-message APIs: the ways one process types into, or posts to, another's window.
    let input = re(
        r"\b(SendInput|WriteConsoleInput[AW]?|PostMessage[AW]?|SendMessage[AW]|PostThreadMessage[AW]?|keybd_event|SetForegroundWindow|AttachThreadInput)\b",
    );
    let spawn = re(r"\bCommand::new\s*\(");
    let process = re(r"\bprocess::");
    let mut f = Vec::new();
    for m in ms {
        if OUTBOUND_EXEMPT.contains(&m.name.as_str()) {
            continue;
        }
        let network = exempt(NETWORK_CRATES, &m.name);
        for path in shipped_files(m)? {
            let src = source(root, &path, true)?;
            let in_crate = src
                .rel
                .strip_prefix(&format!("{}/", m.rel))
                .unwrap_or(&src.rel)
                .to_string();
            let listed = |list: &[(&str, &str)]| list.iter().any(|(c, f)| *c == m.name && *f == in_crate);
            let may_spawn = listed(SPAWN_ALLOWED);
            let names_denied = listed(NOTIFY_NAMES_DENIED);
            let clap = listed(CLAP_BUILDERS);
            for (n, line) in src.lines.iter().enumerate() {
                let hit = if sockets.is_match(line) {
                    Some("a raw socket: tools never open connections of their own (R-SEND-01)")
                } else if !network && ureq.is_match(line) {
                    Some("network use outside caster-claude (R-SEND-01)")
                } else if notify.is_match(line) && !(names_denied && bare_entry.is_match(line)) {
                    Some("a notification or keystroke injection: tools never initiate contact (R-SEND-01)")
                } else if input.is_match(line) {
                    Some("an input or window-message API: tools never type into another window (R-SEND-01)")
                } else if spawn.is_match(line) && !may_spawn && (!clap || process.is_match(line)) {
                    Some(
                        "a process started outside the reviewed spawn sites; list the file in SPAWN_ALLOWED in \
                         xtask/src/capabilities.rs after review (R-SEND-01)",
                    )
                } else {
                    None
                };
                if let Some(msg) = hit {
                    f.push(Finding::new(&src.rel, n + 1, "CAP008", msg));
                }
            }
        }
    }
    Ok(f)
}

/// Every file exemption of [`ENV_ALLOWED`] whose file no longer reads the environment.
pub fn notes(root: &Path, ms: &[Member]) -> Result<Vec<String>> {
    let p = patterns();
    let mut out = Vec::new();
    let requested = ENV_ALLOWED
        .iter()
        .filter(|(c, f, _)| *f != "*" && !ENV_BY_ARCHITECTURE.contains(c));
    for (name, file, reason) in requested {
        let Some(m) = ms.iter().find(|m| m.name == *name) else {
            continue;
        };
        let path = m.dir.join(file);
        let used = path.is_file()
            && source(root, &path, false)?
                .lines
                .iter()
                .any(|l| p.env.iter().any(|r| r.is_match(l)));
        if !used {
            out.push(format!(
                "unused exemption: {name} {file} ({reason}) no longer reads the environment; remove it from \
                 ENV_ALLOWED in xtask/src/capabilities.rs"
            ));
        }
    }
    Ok(out)
}

fn run_at(root: &Path) -> Result<(Vec<Finding>, Vec<String>)> {
    let ms = members(root)?;
    Ok((check(root)?, notes(root, &ms)?))
}

pub fn run(args: &CapabilitiesArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match run_at(&root) {
        Ok((f, notes)) => {
            for n in &notes {
                println!("capabilities: note: {n}");
            }
            report("capabilities", f, "architecture §2")
        }
        Err(e) => fail("capabilities", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::workspace_root;

    /// A temporary workspace with one crate per `(name, manifest deps, lib.rs)`.
    fn fixture(crates: &[(&str, &str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, deps, lib) in crates {
            let d = dir.path().join("crates").join(name);
            std::fs::create_dir_all(d.join("src")).unwrap();
            std::fs::write(d.join("Cargo.toml"), format!("[package]\nname = \"{name}\"\n{deps}")).unwrap();
            std::fs::write(d.join("src/lib.rs"), lib).unwrap();
        }
        dir
    }

    fn rules(f: &[Finding]) -> Vec<&str> {
        f.iter().map(|x| x.rule.as_str()).collect()
    }

    #[test]
    fn notify_names_denied_entries_are_used() {
        // Each exempt file exists and still has a denied program name as a bare list entry; otherwise the entry is
        // stale and comes out of NOTIFY_NAMES_DENIED.
        let root = workspace_root();
        let (notify, bare) = (notify_pattern(), bare_entry_pattern());
        for (krate, file) in NOTIFY_NAMES_DENIED {
            let path = root.join("crates").join(krate).join(file);
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(
                text.lines().any(|l| notify.is_match(l) && bare.is_match(l)),
                "{krate}/{file} no longer lists a denied notification program: remove it from NOTIFY_NAMES_DENIED"
            );
        }
        // The exemption covers only a bare entry, not a call on the same file's other lines.
        assert!(bare.is_match("    \"osascript\","));
        assert!(!bare.is_match("    let c = Command::new(\"osascript\");"));
    }

    #[test]
    fn arch_no_outbound() {
        // The workspace itself: no shipped crate opens a socket, notifies or injects keystrokes.
        let root = workspace_root();
        let found = outbound_findings(&root, &members(&root).unwrap()).unwrap();
        assert!(found.is_empty(), "{found:#?}");

        // Each outbound form is caught in shipped code, and test code is not shipped.
        let dir = fixture(&[
            (
                "caster-state",
                "",
                "fn a() { let _ = std::net::TcpStream::connect(\"127.0.0.1:1\"); }\n\
                 fn b() { std::process::Command::new(\"notify-send\"); }\n\
                 fn c() { let _ = ureq::get(\"https://x\"); }\n\
                 fn d() { run(\"tmux send-keys -t 0 Enter\"); }\n\
                 fn e() { let _ = std::process::Command::new(\"curl\").arg(\"-d\"); }\n\
                 fn f() { unsafe { SendInput(1, inputs, size) }; }\n\
                 #[cfg(test)]\nmod tests { fn t() { let _ = std::net::TcpListener::bind(\"127.0.0.1:0\"); } }\n",
            ),
            ("caster-claude", "", "fn ok() { let _ = ureq::get(\"https://api\"); }\n"),
            (
                "caster-testkit",
                "",
                "fn ok() { let _ = std::net::TcpListener::bind(\"127.0.0.1:0\"); }\n",
            ),
        ]);
        let ms = members(dir.path()).unwrap();
        let found = outbound_findings(dir.path(), &ms).unwrap();
        let lines: Vec<(String, usize)> = found.iter().map(|x| (x.path.clone(), x.line)).collect();
        let lib = "crates/caster-state/src/lib.rs".to_string();
        assert_eq!(
            lines,
            vec![
                (lib.clone(), 1),
                (lib.clone(), 2),
                (lib.clone(), 3),
                (lib.clone(), 4),
                (lib.clone(), 5),
                (lib, 6)
            ],
            "{found:#?}"
        );
        assert!(found.iter().all(|x| x.rule == "CAP008"));
    }

    #[test]
    fn capabilities_flags_env_var_in_fixture_crate() {
        let dir = fixture(&[
            (
                "caster-state",
                "",
                "pub fn home() -> Option<String> { std::env::var(\"HOME\").ok() }\n",
            ),
            (
                "caster-flow",
                "",
                "use std::env;\n// std::env::var(\"X\") in a comment is fine\nfn f() { let _ = env::var_os(\"X\"); }\n",
            ),
            (
                "caster-doctor",
                "",
                "use std::env::{args, var};\nfn f() { let _ = (args(), var(\"X\")); }\n",
            ),
            ("caster", "", "fn f() { let _ = std::env::vars(); }\n"),
            ("caster-op", "", "fn f() { let _ = std::env::var(\"X\"); }\n"),
        ]);
        std::fs::write(
            dir.path().join("crates/caster-op/src/env.rs"),
            "fn d() { std::env::vars_os(); }\n",
        )
        .unwrap();
        let found = check(dir.path()).unwrap();
        let env: Vec<(String, usize)> = found
            .iter()
            .filter(|x| x.rule == "CAP005")
            .map(|x| (x.path.clone(), x.line))
            .collect();
        assert_eq!(
            env,
            vec![
                ("crates/caster-doctor/src/lib.rs".to_string(), 1),
                ("crates/caster-flow/src/lib.rs".to_string(), 3),
                ("crates/caster-op/src/lib.rs".to_string(), 1),
                ("crates/caster-state/src/lib.rs".to_string(), 1),
            ],
            "{found:#?}"
        );
    }

    #[test]
    fn the_workspace_has_no_caster_guard() {
        let root = workspace_root();
        let ms = members(&root).unwrap();
        assert!(ms.iter().all(|m| m.name != "caster-guard"));
        assert!(!root.join("crates/caster-guard").exists());
        let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
        assert!(!lock.contains("name = \"caster-guard\""));
    }

    #[test]
    fn no_cockpit_remains_outside_the_ledger_compatibility_types() {
        let root = workspace_root();
        let ms = members(&root).unwrap();
        assert!(ms.iter().all(|m| m.name != "caster-cockpit"));
        for rel in [
            "crates/caster-cockpit",
            "crates/caster/src/cockpit.rs",
            "docs/src/guides/cockpit.md",
            "docs/assets/cockpit.svg",
            "docs/assets/cockpit-conversation.svg",
            "docs/assets/cockpit-map.svg",
            "fixtures/cockpit-tests.txt",
            "fixtures/legacy/origin.caster.toml",
        ] {
            assert!(!root.join(rel).exists(), "{rel} still exists");
        }
        let out = std::process::Command::new("git")
            .args(["ls-files", "-z"])
            .current_dir(&root)
            .output()
            .expect("git ls-files runs");
        assert!(out.status.success(), "git ls-files failed");
        let needle = ["cock", "pit"].concat();
        let mut hits = Vec::new();
        for rel in String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|r| !r.is_empty())
        {
            if COCKPIT_ALLOWED.iter().any(|a| match a.strip_suffix("/**") {
                Some(dir) => rel.starts_with(&format!("{dir}/")),
                None => rel == *a,
            }) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue; // missing (a staged deletion) or not text
            };
            for (i, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&needle) {
                    hits.push(format!("{rel}:{}", i + 1));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "the cockpit is named outside the allow-list:\n{}",
            hits.join("\n")
        );
    }

    /// Tracked files that may still name the removed cockpit: history and owner-gated text, the ledger's
    /// compatibility types and their generated mirrors, the tolerant config and its tests, and the policy spec.
    const COCKPIT_ALLOWED: &[&str] = &[
        "CHANGELOG.md",
        "docs/design/**",
        "docs/process/**",
        "AGENTS.md",
        "crates/caster-contracts/src/ledger.rs",
        "schemas/v1/**",
        "crates/caster-app/ipc.json",
        "app/src/lib/gen/**",
        "crates/caster-state/src/ops.rs",
        "crates/caster-doctor/src/checks/rules.rs",
        "crates/caster-contracts/tests/contracts.rs",
        "crates/caster-core/src/config.rs",
        "crates/caster-core/src/config/tests.rs",
        "crates/caster-cli/tests/cli.rs",
        "crates/caster-hooks/src/spec.rs",
        "fixtures/policy/**",
        "xtask/src/capabilities.rs",
    ];

    #[test]
    fn capabilities_reports_an_unused_requested_exemption() {
        let dir = fixture(&[("caster-io", "", "")]);
        let proc_rs = dir.path().join("crates/caster-io/src/proc.rs");
        std::fs::write(&proc_rs, "fn inherited(n: &str) { std::env::var_os(n); }\n").unwrap();
        let ms = members(dir.path()).unwrap();
        // In use: no note, no finding.
        assert!(notes(dir.path(), &ms).unwrap().is_empty());
        assert!(check(dir.path()).unwrap().is_empty());
        // The read is gone (only a comment names it): the exemption is reported as unused.
        std::fs::write(&proc_rs, "// std::env::var_os(n) was here\nfn inherited() {}\n").unwrap();
        let unused = notes(dir.path(), &ms).unwrap();
        assert_eq!(unused.len(), 1, "{unused:?}");
        assert!(
            unused[0].starts_with("unused exemption: caster-io src/proc.rs"),
            "{unused:?}"
        );
    }

    #[test]
    fn capabilities_tiers_and_network_rules() {
        let dir = fixture(&[
            (
                "caster-state",
                "[dependencies]\ncaster-flow = { path = \"../caster-flow\" }\n",
                "",
            ),
            (
                "caster-flow",
                "[dependencies]\ncaster-io = { path = \"../caster-io\" }\nureq = \"3\"\n",
                "",
            ),
            (
                "caster-io",
                "[dependencies]\ncaster-contracts = { path = \"../caster-contracts\" }\n",
                "",
            ),
            ("caster-contracts", "[dependencies]\ntokio = \"1\"\n", ""),
            (
                "caster-cli",
                "[dependencies]\ncaster-core = { path = \"../caster-core\" }\n",
                "",
            ),
            (
                "caster-core",
                "[dev-dependencies]\ncaster-testkit = { path = \"../caster-testkit\" }\n",
                "",
            ),
            ("caster-hooks", "[dependencies]\nratatui = \"0.30\"\n", ""),
            ("caster-claude", "[dependencies]\nureq = \"3\"\n", ""),
            (
                "caster-adopt",
                "[dev-dependencies]\ncaster-testkit = { path = \"../caster-testkit\" }\n",
                "",
            ),
            ("caster-extra", "", ""),
        ]);
        let found = check(dir.path()).unwrap();
        let has = |path: &str, rule: &str| found.iter().any(|x| x.path.starts_with(path) && x.rule == rule);
        assert!(has("crates/caster-state/", "CAP001"), "tier 3 on tier 3: {found:#?}");
        assert!(has("crates/caster-cli/", "CAP001"), "cli takes contracts and op only");
        assert!(
            has("crates/caster-core/", "CAP001"),
            "a tier-2 crate cannot dev-depend on testkit"
        );
        assert!(has("crates/caster-extra/", "CAP001"), "unknown crate");
        assert!(has("crates/caster-flow/", "CAP002"));
        assert!(has("crates/caster-contracts/", "CAP003"));
        assert!(has("crates/caster-hooks/", "CAP004"));
        assert!(!has("crates/caster-claude/", "CAP002"));
        assert!(!has("crates/caster-io/", "CAP001"));
        assert!(!has("crates/caster-adopt/", "CAP001"));
    }

    #[test]
    fn capabilities_confine_the_app_apis_to_their_files() {
        let dir = fixture(&[(
            "caster-app",
            "",
            "fn a() { let _ = std::process::Command::new(\"git\"); }\n\
             fn b(app: &App) { tauri::WebviewWindowBuilder::new(app, \"x\", u); }\n\
             fn c() { let _ = dirs::data_local_dir(); }\n\
             fn d(app: &App) { let _ = app.path().app_data_dir(); }\n\
             fn e() { set_clipboard(\"x\"); }\n\
             fn f() { caster_claude::attach::open_terminal(\"s\"); }\n\
             fn g() { unsafe { x() } }\n\
             fn h(app: &App) { app.notification().builder(); }\n\
             fn i() { let _ = FileDialogBuilder::new(); }\n\
             fn j() { dialog.pick_folder(); dialog.pick_file(); }\n\
             // dirs::data_local_dir() in a comment is fine\n\
             #[cfg(test)]\n\
             mod tests { fn t() { let _ = dirs::home_dir(); } }\n",
        )]);
        let root = dir.path();
        let app = root.join("crates/caster-app/src");
        for (file, body) in [
            ("version.rs", "fn v() { caster_io::proc::run(\"caster\", &[], &o); }\n"),
            ("adopt.rs", "fn a() { caster_io::proc::run(\"caster\", &[], &o); }\n"),
            (
                "window.rs",
                "fn w(a: &A) { tauri::WebviewWindowBuilder::new(a, \"main\", u); }\n",
            ),
            ("paths.rs", "fn p() { let _ = dirs::data_local_dir(); }\n"),
            ("send.rs", "fn s() { clipboard_write(\"x\"); open_terminal(\"s\"); }\n"),
            ("notify.rs", "fn n(app: &App) { app.notification(); }\n"),
            ("confirm.rs", "fn c() { let _ = dialog.blocking_pick_folder(); }\n"),
            ("other.rs", "fn o() { let _ = tempdir.path().join(\"x\"); }\n"),
        ] {
            std::fs::write(app.join(file), body).unwrap();
        }
        let found = app_findings(root, &members(root).unwrap()).unwrap();
        let lines: Vec<(String, usize)> = found
            .iter()
            .map(|x| (x.path.rsplit('/').next().unwrap().to_string(), x.line))
            .collect();
        let lib = |l: usize| ("lib.rs".to_string(), l);
        assert_eq!(
            lines,
            [
                lib(1),
                lib(2),
                lib(3),
                lib(4),
                lib(5),
                lib(6),
                lib(7),
                lib(8),
                lib(9),
                lib(10),
            ],
            "{found:#?}"
        );
        assert!(found.iter().all(|x| x.rule == "CAP011"));
        // The repository's own app keeps every rule.
        let ws = crate::util::workspace_root();
        assert_eq!(app_findings(&ws, &members(&ws).unwrap()).unwrap(), Vec::new());
    }

    #[test]
    fn app_has_no_claude_session_flags() {
        let dir = fixture(&[(
            "caster-app",
            "",
            "fn a() { argv(\"--bg\"); }\n\
             fn b() { argv(\"--print\"); }\n\
             fn c() { argv(\"-p\"); }\n\
             fn d() { argv(\"--resume\"); }\n\
             fn e() { argv(\"--continue\"); }\n\
             fn f() { argv(\"respawn\"); }\n\
             fn g() { caster_claude::attach::open_console(&argv, cwd); }\n\
             fn h() { argv(\"up\"); argv(\"--plan\"); argv(\"--json\"); }\n",
        )]);
        let root = dir.path();
        // `open_console` is allowed in src/console.rs only; the flags are allowed nowhere, that file included.
        std::fs::write(
            root.join("crates/caster-app/src/console.rs"),
            "fn o() { caster_claude::attach::open_console(&a, c); }\nfn p() { argv(\"--bg\"); }\n",
        )
        .unwrap();
        let found = app_findings(root, &members(root).unwrap()).unwrap();
        let mut lines: Vec<(String, usize)> = found
            .iter()
            .map(|x| (x.path.rsplit('/').next().unwrap().to_string(), x.line))
            .collect();
        lines.sort();
        let at = |f: &str, l: usize| (f.to_string(), l);
        assert_eq!(
            lines,
            [
                at("console.rs", 2),
                at("lib.rs", 1),
                at("lib.rs", 2),
                at("lib.rs", 3),
                at("lib.rs", 4),
                at("lib.rs", 5),
                at("lib.rs", 6),
                at("lib.rs", 7),
            ],
            "{found:#?}"
        );
        assert!(found.iter().all(|x| x.rule == "CAP011"));
        // The repository's own app has none of them.
        let ws = crate::util::workspace_root();
        assert_eq!(app_findings(&ws, &members(&ws).unwrap()).unwrap(), Vec::new());
    }

    #[test]
    fn capabilities_claude_client_and_include_dir_rules() {
        let dir = fixture(&[
            (
                "caster-hooks",
                "",
                "fn a(home: &Path) { std::fs::read(home.join(\".claude\")); }\n\
                 fn b() { std::process::Command::new(\"claude\"); }\n\
                 const DENY: &str = \".claude/.credentials.json\";\n\
                 fn c(project: &Path) { std::fs::read(project.join(\".claude\").join(\"settings.json\")); }\n\
                 fn d(h: &Path) { std::fs::read(h.join(\".claude.json\")); }\n\
                 #[cfg(test)]\nmod tests;\n",
            ),
            (
                "caster-claude",
                "",
                "fn ok() { std::process::Command::new(\"claude\"); }\n\
                 fn agent() { ureq::Agent::config_builder().timeout_global(None).build(); }\n",
            ),
            (
                "caster-templates",
                "",
                "static D: Dir = include_dir!(\"$CARGO_MANIFEST_DIR/t\");\n",
            ),
            (
                "caster-adopt",
                "",
                "static D: Dir = include_dir!(\"$CARGO_MANIFEST_DIR/t\");\n",
            ),
        ]);
        // An external test module is not shipped code.
        std::fs::write(
            dir.path().join("crates/caster-hooks/src/tests.rs"),
            "fn t(home: &Path) { std::fs::read(home.join(\".claude\")); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("crates/caster-adopt/build.rs"),
            "fn main() { println!(\"cargo:rerun-if-changed=t\"); }\n",
        )
        .unwrap();
        let found = check(dir.path()).unwrap();
        let claude: Vec<usize> = found.iter().filter(|x| x.rule == "CAP006").map(|x| x.line).collect();
        assert_eq!(claude, vec![1, 2, 5], "{found:#?}");
        assert!(
            found
                .iter()
                .all(|x| x.rule != "CAP006" || x.path.contains("caster-hooks"))
        );
        assert_eq!(rules(&found).iter().filter(|r| **r == "CAP007").count(), 1);
        let inc: Vec<&str> = found
            .iter()
            .filter(|x| x.rule == "CAP009")
            .map(|x| x.path.as_str())
            .collect();
        assert_eq!(inc, vec!["crates/caster-templates/build.rs"]);
    }
}
