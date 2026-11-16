//! caster-policy: the pure policy engine (architecture §11, §7.6).
//!
//! It performs no I/O except two optional callbacks: canonicalisation, and reading a script a command runs
//! ([`BashContext::read_script_file`], or the text-only [`BashContext::read_script`]). Every list of paths and
//! commands it denies arrives as data in a [`PolicySpec`] (the primary side, built by `caster_hooks::policy_spec`)
//! or a [`GuardSpec`] (the executor side, built by
//! `caster_exec::guard_spec`); the crate itself names no tool, except, with the `primary` feature only, the
//! desktop app's launch forms that R-OWN-01 denies whatever the spec lists (app.md §4.1).
//!
//! The default feature `primary` compiles the non-executor actors and the rule texts. `caster-guard` depends on
//! this crate without it, so the guard binary carries only the executor actor, the git rules, the path rules and
//! neutral messages (architecture §2).
//!
//! The types below are frozen by the bootstrap (build plan §1.2): the implementing slice fills in the functions
//! and may add private items and new `pub` items, but does not change these types.
//!
//! A deny's `rule` is a rule ID of `methodology/rules.toml` (`R-GIT-01` ...), or one of two markers for a
//! command no rule can read: [`RULE_UNPARSABLE`] (the lexer failed and the spec fails closed) and
//! [`RULE_DYNAMIC`] (the command name, or a path a confined actor writes, is only known when it runs). The
//! guard's denies carry a neutral kind instead (see [`guard_check`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

mod engine;
pub mod git;
mod guard;
pub mod lex;
pub mod paths;
mod sha256;
mod texts;

pub use engine::{RULE_DYNAMIC, RULE_UNPARSABLE};
pub use guard::guard_check_with;
pub use texts::{GUARD_KINDS, GUARD_REASON};

/// Who is acting. With the `primary` feature off, only [`Actor::Executor`] exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Actor {
    /// A session that is none of the roles below: the universal rules plus the raw-push denial.
    #[cfg(feature = "primary")]
    Interactive,
    #[cfg(feature = "primary")]
    Orchestrator,
    #[cfg(feature = "primary")]
    Lane,
    #[cfg(feature = "primary")]
    Fixer,
    #[cfg(feature = "primary")]
    Reviewer,
    #[cfg(feature = "primary")]
    BriefWriter,
    #[cfg(feature = "primary")]
    Merger,
    #[cfg(feature = "primary")]
    Scribe,
    #[cfg(feature = "primary")]
    Digest,
    /// Any other subagent: the lane restrictions except worktree confinement. The default, because it is the
    /// conservative choice when a spec is built without naming an actor.
    #[cfg(feature = "primary")]
    #[default]
    Subagent,
    /// A secondary executor, checked through the guard binary.
    #[cfg_attr(not(feature = "primary"), default)]
    Executor,
}

/// A command a spec denies.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommandMatch {
    /// The command's basename (lowercased, without extension) equals `name` and its arguments start with
    /// `args`; empty `args` matches every invocation.
    Name { name: String, args: Vec<String> },
    /// The SHA-256 (lowercase hex) of the command's lowercased basename without extension. Executor specs use
    /// only this form, so `guard-policy.json` names no tool (architecture §12.2).
    Sha256 { basename_sha256: String },
}

/// The directories a spec reasons about. Every path is absolute and already resolved by the builder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Roots {
    /// The acting lane's worktree root, when the actor works in one.
    pub worktree: Option<PathBuf>,
    /// The repository's main root.
    pub repo: PathBuf,
    /// The integration worktree, when it differs from the main root.
    pub integration: Option<PathBuf>,
    /// `paths.briefs`, absolute.
    pub briefs: Option<PathBuf>,
    /// `paths.reviews`, absolute.
    pub reviews: Option<PathBuf>,
    /// `paths.decisions`, absolute.
    pub decisions: Option<PathBuf>,
    /// `paths.status`, absolute: the orchestrator's merge ledger, which lanes never write.
    pub status: Option<PathBuf>,
    /// The git common dir; its `caster/` subdirectory is never writable by agents.
    pub git_common: Option<PathBuf>,
    /// The project's ops dir.
    pub ops: Option<PathBuf>,
    /// Executor homes: never readable or writable by agents.
    pub executor_homes: Vec<PathBuf>,
    /// The user's home, for `~` expansion.
    pub home: Option<PathBuf>,
}

/// A project-specific Bash rule (`R-PROJ-*`, from `[policy] deny_bash`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct BashRule {
    /// The rule's ID, for example `R-PROJ-1`.
    pub id: String,
    /// A regex over the command.
    pub pattern: String,
    /// A regex that, when it matches too, lets the command pass.
    pub unless: Option<String>,
    pub reason: String,
}

impl BashRule {
    pub fn new(
        id: impl Into<String>,
        pattern: impl Into<String>,
        unless: Option<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            pattern: pattern.into(),
            unless,
            reason: reason.into(),
        }
    }
}

/// The orchestrator context guard (R-CTX-01).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GuardMode {
    #[default]
    Deny,
    Warn,
    Off,
}

/// What a check answers when it cannot decide (an unparsable command, an ambiguous option).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FailMode {
    /// Deny.
    #[default]
    Closed,
    /// Allow.
    Open,
}

/// The primary-side spec: everything a check needs, filled by `caster_hooks::policy_spec` from the trusted
/// config (architecture §4.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PolicySpec {
    pub actor: Actor,
    /// `git.remote`.
    pub remote: String,
    /// `git.integration`.
    pub integration: String,
    /// The refs `caster push` may update.
    pub push_refs: Vec<String>,
    /// Protected branches.
    pub protected: Vec<String>,
    /// `[guard] protected_paths`, with `{paths.<key>}` expanded.
    pub protected_paths: Vec<String>,
    /// `git.hooks_path`: the only hooks dir a `-c core.hooksPath=` may name (relative, or under the main root).
    pub hooks_path: String,
    pub roots: Roots,
    /// Credential paths: the built-in list plus `policy.secret_paths`.
    pub secret_paths: Vec<String>,
    /// Commands denied to this actor.
    pub denied_commands: Vec<CommandMatch>,
    /// Owner commands as argv prefixes, for example `["caster", "go"]` (R-OWN-01).
    pub owner_commands: Vec<Vec<String>>,
    /// Argv prefixes of the registry's Read-effect ops, for the reviewer's allowlist (R-REV-01), for example
    /// `["caster", "status"]`. Empty: no `caster` op is on the allowlist.
    pub read_commands: Vec<Vec<String>>,
    /// `gate.verify`, `gate.fast` and `review.test_commands`: the reviewer allowlist's commands.
    pub test_commands: Vec<String>,
    /// `[policy] deny_bash` (R-PROJ-*).
    pub deny_bash: Vec<BashRule>,
    pub orchestrator_guard: GuardMode,
    /// `orchestrator.max_read_lines`.
    pub max_read_lines: u32,
    pub fail: FailMode,
}

/// The executor-side spec, and the only spec the guard reads. It holds no secret paths and no ops or vendor
/// roots: everything outside the clone and `read_also` is denied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GuardSpec {
    /// The executor's clone: the only writable root.
    pub clone: PathBuf,
    /// Directories readable besides the clone (the shim dir, the temp dir).
    pub read_also: Vec<PathBuf>,
    pub remote: String,
    pub integration: String,
    pub hooks_path: String,
    /// Only [`CommandMatch::Sha256`] entries.
    pub denied_commands: Vec<CommandMatch>,
    pub fail: FailMode,
}

/// The decision of a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Verdict {
    Allow,
    /// `rule` is a rule ID such as `R-GIT-01`; `hint` is the exact command to use instead, when there is one.
    Deny {
        rule: &'static str,
        reason: String,
        hint: Option<String>,
    },
    Ask {
        rule: &'static str,
        reason: String,
    },
}

impl Verdict {
    pub fn is_allow(&self) -> bool {
        matches!(self, Verdict::Allow)
    }

    pub fn is_deny(&self) -> bool {
        matches!(self, Verdict::Deny { .. })
    }

    /// The rule that decided a deny or an ask.
    pub fn rule(&self) -> Option<&'static str> {
        match self {
            Verdict::Allow => None,
            Verdict::Deny { rule, .. } | Verdict::Ask { rule, .. } => Some(rule),
        }
    }
}

/// The shell a command is written for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Shell {
    /// POSIX sh and bash (Git Bash on Windows).
    #[default]
    Sh,
    PowerShell,
}

/// How a path is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Access {
    Read,
    Write,
    /// A recursive read of a directory (the Grep and Glob tools): it reaches every file below the path.
    Search,
}

/// One tool call as the guard sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case")]
#[non_exhaustive]
pub enum GuardCall {
    /// `--format toolcall`: the `tool_name` and `tool_input` an executor CLI sends its hooks.
    Tool { name: String, input: Value },
    /// `--format argv`: the command after `--`.
    Argv { argv: Vec<String> },
}

/// The input of [`guard_check`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GuardInput {
    /// The directory relative paths resolve against.
    pub cwd: PathBuf,
    pub call: GuardCall,
}

impl GuardInput {
    pub fn new(cwd: impl Into<PathBuf>, call: GuardCall) -> Self {
        Self { cwd: cwd.into(), call }
    }
}

/// A canonicalisation callback: the canonical form of an existing path, `None` when it does not exist.
pub type Canon<'a> = &'a dyn Fn(&Path) -> Option<PathBuf>;

/// A script reader for [`BashContext::read_script`]: the text of the file at an absolute path, `None` when it is
/// not read.
pub type ReadScript<'a> = &'a dyn Fn(&Path) -> Option<String>;

/// The most bytes of a script file a reader reads and passes to the policy (app.md §4.1): a larger file is not read
/// in full ([`ScriptFile::Unreadable`]), so a hook's latency stays bounded whatever a command names.
pub const SCRIPT_MAX_BYTES: u64 = 256 * 1024;

/// How many bytes of a file [`script_file`] does not pass as text it keeps as its `head`.
const SCRIPT_HEAD_BYTES: usize = 64;

/// How far into a file [`script_file`] looks for the NUL that marks a binary's first line: bash's own test before
/// it runs a file without `#!` as a script (`check_binary_file`, 80 bytes).
const BINARY_LINE_BYTES: usize = 80;

/// The magic numbers of native executables a kernel loads itself: ELF, PE (`MZ`), Mach-O (32 and 64 bit, either
/// byte order) and fat Mach-O.
const EXECUTABLE_MAGICS: &[&[u8]] = &[
    b"\x7fELF",
    b"MZ",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
];

/// What a [`ReadScriptFile`] reader found at the path of a script a command runs (R-OWN-01, app.md §4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScriptFile {
    /// The file's whole text: UTF-8, at most [`SCRIPT_MAX_BYTES`], with no NUL, a leading byte-order mark removed.
    /// R-OWN-01 refuses running it when the text names the desktop app, whichever way it is run.
    Text(String),
    /// A native executable that is not text: it starts with the magic number of an ELF, PE or Mach-O file and has a
    /// NUL in its first line (within the first 80 bytes, as bash looks). Run by its path, the kernel loads it and
    /// bash refuses to run it as a script, so R-OWN-01 lets it pass; run through an interpreter (`sh x`,
    /// `source x`), the check cannot clear it and refuses it like [`ScriptFile::Unreadable`]. A file built to look
    /// like an executable while holding shell text is no more than a compiled program that starts the app, which no
    /// read of a file can catch.
    Binary,
    /// A file that exists but that the reader did not pass as text: larger than [`SCRIPT_MAX_BYTES`], not UTF-8
    /// (or holding a NUL), a failed open or read, or a network path it does not open ([`ScriptPath::Remote`]).
    /// `head` is the start of the file (its first bytes, invalid UTF-8 replaced) when they were read, else empty.
    /// R-OWN-01 refuses running it however it is run, because the check cannot clear it: a shell that falls back to
    /// running a file as a script may drop its NULs (dash does), so even text in UTF-16 is not safe by its path.
    Unreadable { head: String },
}

/// A script reader for [`BashContext::read_script_file`]: what is at an absolute path, `None` when there is no
/// regular file there (missing, a directory, a device).
pub type ReadScriptFile<'a> = &'a dyn Fn(&Path) -> Option<ScriptFile>;

/// What a reader passes on for the bytes it read of a file, at most `SCRIPT_MAX_BYTES + 1` of them (pure): UTF-8
/// text of at most [`SCRIPT_MAX_BYTES`] bytes without a NUL is [`ScriptFile::Text`] (a UTF-8 byte-order mark
/// removed); a native executable is [`ScriptFile::Binary`]; anything else (more bytes, another encoding, other
/// bytes with a NUL) is [`ScriptFile::Unreadable`] with its head.
pub fn script_file(bytes: &[u8]) -> ScriptFile {
    if bytes.len() as u64 <= SCRIPT_MAX_BYTES {
        let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        if let Ok(text) = std::str::from_utf8(body)
            && !text.contains('\0')
        {
            return ScriptFile::Text(text.to_string());
        }
    }
    let first = &bytes[..bytes.len().min(BINARY_LINE_BYTES)];
    let first = first.split(|b| *b == b'\n').next().unwrap_or_default();
    if EXECUTABLE_MAGICS.iter().any(|m| bytes.starts_with(m)) && first.contains(&0) {
        return ScriptFile::Binary;
    }
    let head = &bytes[..bytes.len().min(SCRIPT_HEAD_BYTES)];
    ScriptFile::Unreadable {
        head: String::from_utf8_lossy(head).into_owned(),
    }
}

/// Where a script path points, from its text alone: a reader opens only a [`ScriptPath::Local`] one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScriptPath {
    /// A path on a local drive: the reader may open it. The text of a path cannot tell a mapped network drive
    /// (`Z:\`) or a stalled disk from a local one, so a reader may still wait on those for as long as the OS does,
    /// as any other look at such a path in the hook would.
    Local,
    /// A network share or a device namespace (`\\server\share`, `//server/share`, `\\.\`, `\\?\UNC\`): opening it
    /// could hold the hook on the network, so the reader does not, and gives [`ScriptFile::Unreadable`] with an empty
    /// head.
    Remote,
    /// A Windows reserved device name (`nul`, `con`, `com1` ...), whatever its directory or extension: no file
    /// to read, so the reader gives `None`.
    Device,
}

/// Classifies a script path a reader is about to open (pure: it looks at the text of the path only).
pub fn script_path(path: &Path) -> ScriptPath {
    use std::path::{Component, Prefix};
    if let Some(Component::Prefix(p)) = path.components().next()
        && !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    {
        return ScriptPath::Remote;
    }
    let reserved = cfg!(windows)
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
            let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_lowercase();
            let numbered = |p: &str| stem.len() == 4 && stem.starts_with(p) && stem.as_bytes()[3].is_ascii_digit();
            matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
                || numbered("com")
                || numbered("lpt")
        });
    if reserved {
        ScriptPath::Device
    } else {
        ScriptPath::Local
    }
}

/// Facts about where a command runs that [`check_bash`] cannot take: the hook passes them from its input.
///
/// Construct it with `BashContext::default()` and set the fields that are known.
#[derive(Clone, Copy, Default)]
#[non_exhaustive]
pub struct BashContext<'a> {
    /// The directory the command starts in. Without it, the actor's natural root: the lane worktree, the
    /// integration worktree for the merger, else the main root.
    pub cwd: Option<&'a Path>,
    /// The branch checked out in `cwd`, read by the hook from the worktree's `HEAD` without spawning git.
    /// Without it, a command run outside a lane worktree is taken to run on the integration branch.
    pub branch: Option<&'a str>,
    /// Canonicalises an existing directory (the hooks pass dunce), as for [`check_path`].
    pub canon: Option<Canon<'a>>,
    /// Reads the text of a script file a command runs, by its absolute path: `None` when it cannot or should not
    /// (missing, not text, too large). With it, R-OWN-01 also refuses running a script whose text names the desktop
    /// app (app.md §4.1); without it, scripts are not read and the check covers the command line only.
    pub read_script: Option<ReadScript<'a>>,
    /// Reads a script file a command runs, as [`ScriptFile`]: like `read_script`, and also says when a file
    /// exists but was not passed as text (too large, not UTF-8, unreadable), which R-OWN-01 then refuses rather
    /// than allows, or is a native executable. Because its text is UTF-8 with no NUL, a file run by its path is
    /// checked whether or not it has a `#!` line (a shell runs a text file without one as a script). It takes
    /// precedence over `read_script` when both are set. The hooks and the merge's acceptance
    /// pass it.
    pub read_script_file: Option<ReadScriptFile<'a>>,
}

impl std::fmt::Debug for BashContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BashContext")
            .field("cwd", &self.cwd)
            .field("branch", &self.branch)
            .field("canon", &self.canon.map(|_| "fn"))
            .field("read_script", &self.read_script.map(|_| "fn"))
            .field("read_script_file", &self.read_script_file.map(|_| "fn"))
            .finish()
    }
}

fn no_canon(_: &Path) -> Option<PathBuf> {
    None
}

fn verdict(out: engine::Out) -> Verdict {
    match out {
        engine::Out::Allow => Verdict::Allow,
        engine::Out::Deny(h) => {
            let (reason, hint) = texts::texts(&h);
            Verdict::Deny {
                rule: h.rule.id(),
                reason,
                hint,
            }
        }
        engine::Out::Ask(h) => {
            let (reason, _) = texts::texts(&h);
            Verdict::Ask {
                rule: h.rule.id(),
                reason,
            }
        }
    }
}

/// Checks one Bash or PowerShell command for the spec's actor. `background` is the tool's
/// `run_in_background` flag (R-LANE-01).
pub fn check_bash(p: &PolicySpec, command: &str, shell: Shell, background: bool) -> Verdict {
    check_bash_with(p, command, shell, background, &BashContext::default())
}

/// [`check_bash`] with the facts of where the command runs. The orchestrator's context guard answers
/// [`Verdict::Ask`] in `warn` mode; every other rule denies.
pub fn check_bash_with(p: &PolicySpec, command: &str, shell: Shell, background: bool, ctx: &BashContext) -> Verdict {
    let view = engine::View::from_policy(p);
    let canon: &dyn Fn(&Path) -> Option<PathBuf> = match ctx.canon {
        Some(c) => c,
        None => &no_canon,
    };
    let base = view.default_cwd();
    let cwd = match ctx.cwd {
        Some(c) => paths::normalize(&c.to_string_lossy(), &base, view.home(), canon),
        None => base,
    };
    let at = engine::At {
        cwd,
        branch: ctx.branch.map(str::to_string),
        canon,
        read: ctx
            .read_script_file
            .map(engine::Reader::File)
            .or(ctx.read_script.map(engine::Reader::Text)),
    };
    verdict(view.command(command, shell, background, &at))
}

/// Checks one path a tool reads or writes. `canon` canonicalises an existing directory (the hooks pass dunce),
/// so that a junction or symlink inside a worktree cannot point out of it.
pub fn check_path(
    p: &PolicySpec,
    raw: &str,
    cwd: &Path,
    access: Access,
    canon: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Verdict {
    let view = engine::View::from_policy(p);
    verdict(view.path(raw, cwd, access, canon))
}

/// The executor guard's check. Reasons are always neutral: no rule ID, no rule text, no tool name (§7.6).
///
/// A deny's `rule` is a neutral kind: `path`, `publish`, `hooks`, `history`, `branch`, `command`, `dynamic`
/// or `input`; its reason is [`GUARD_REASON`]. Use [`guard_check_with`] to follow links inside the clone.
pub fn guard_check(g: &GuardSpec, input: &GuardInput) -> Verdict {
    guard_check_with(g, input, &no_canon)
}
