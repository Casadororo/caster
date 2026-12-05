//! Discovery, loading, trust, scope, presets and the `explain` key table (architecture §4).
//!
//! There are two config files, kept strictly apart: the committed `caster.toml` holds the project's process facts
//! and the user config holds machine facts. A key in the wrong file fails with `CONFIG_SCOPE` naming the file
//! that owns it ([`scope_check`]); [`explain`] gives a key's owning file, default and documentation.
//!
//! Precedence, highest first: CLI flag, `CASTER_*` variable, the user `[projects.<id>]` block (machine facts
//! only), `caster.toml`, preset defaults. The first three are the callers'; loading here layers `caster.toml`
//! over the defaults of the detected [`Preset`] (`gate.fast` and `lane.setup` when the file leaves them out).
//!
//! **Trust** (§4.3). A lane can edit the `caster.toml` in its own worktree, so enforcement reads the main root's
//! copy through [`Project::discover_trusted`], which follows the worktree's `.git` file to its `gitdir` and then
//! `commondir` without spawning git.
//!
//! **Findings** of [`validate`], [`scope_check`], [`unknown_keys`], [`lint_project`] and [`lint_user`]:
//!
//! | ID | Level | What |
//! |---|---|---|
//! | CFG001 | error | not valid TOML, a wrong type, or a required key missing (`schema`, `project.id`, `gate.verify`) |
//! | CFG002 | error | a key in the wrong file (`CONFIG_SCOPE`) |
//! | CFG003 | error | a schema this version does not read, or schema 1 for a config with `[specialists]` or `[proof]` |
//! | CFG004 | error | `[ids]`: a pattern outside the subset, an empty separator, a bad `review_key` |
//! | CFG005 | error | `[commits]`: a template that does not compile |
//! | CFG006 | error | `project.id` is not a file-name slug |
//! | CFG007 | warn | `project.owner_language` unknown, or `[questions]` that is not used |
//! | CFG008 | error | a regex that does not compile (`git.remote_url`, `policy.deny_bash`) |
//! | CFG009 | error | a glob that does not compile |
//! | CFG010 | error | an unknown `{paths.<key>}` placeholder in `guard.protected_paths` |
//! | CFG011 | error | a count or a time that must be positive is zero |
//! | CFG012 | error | an empty or malformed git name (`git.remote`, `git.integration_branch`, `git.hooks_path`) |
//! | CFG013 | warn | `git.push_refs` is empty: nothing can be pushed |
//! | CFG014 | error | a `[paths]` entry that is absolute or leaves the repository |
//! | CFG015 | error | an owner gate without a name or covers, or a name used twice |
//! | CFG016 | warn | a role without a model, or an unknown effort |
//! | CFG017 | warn | an empty list the method relies on (`brief.sections`, `review.lenses`) |
//! | CFG020 | warn | a key this version does not know (often a typo) |
//! | CFG030 | error | `[specialists]`: slices, owns or class paths that overlap between specialists |
//! | CFG031 | error | a `charter` that is not `<TRACK>0` or not covered by its `slices`; no `head` once a specialist exists |
//! | CFG032 | error | a specialist ID outside `[a-z][a-z0-9-]{0,31}`; a `models` key that is not an engine role |
//! | CFG033 | error | class `paths` outside `owns`; a `sample` outside 0.05 to 1 |
//! | CFG034 | error | a display name duplicated (case, spacing and accents aside), an owner act word, another specialist's ID (or `head`), or shaped like `Q<n>`, `R<n>` or a slice ID |
//! | CFG035 | error | a `produces` path inside another specialist's `owns`, or naming an unknown specialist |

mod names;
mod specialists;

pub use names::{DisplayNames, fold_name, substitute_display_names};
pub use specialists::{
    Handoffs, foreign_handoffs, is_charter_slice, is_control_slice, is_specialist_id, path_inside, paths_overlap,
    specialist_of,
};

use crate::conventions::Conventions;
use crate::ids::IdGrammar;
use caster_contracts::config::{
    CONFIG_SCHEMA, CONFIG_SCHEMA_MAX, ConfigFile, ConfigFinding, DenyBashRule, FindingLevel, KeyDoc, LaneBranchGlob,
    OwnerGate, ProducedPath, ProjectConfig, RolesSection, SpecialistClass, SpecialistSection, UserConfig, UserProject,
};
use caster_contracts::economy::{BudgetCfg, CostWeights};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{ConfigSource, ProjectHandle, same_path};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// The project config's file name.
pub const PROJECT_FILE: &str = "caster.toml";

/// The gate command `caster init` writes when neither the preset nor the owner gives one (E5a, engine.md §10): an
/// `echo` that passes every commit until the owner sets the project's own. `caster doctor` warns while it is the
/// gate (GIT003).
pub const BOOTSTRAP_VERIFY: &str = r#"echo "caster: bootstrap gate, no build yet; set gate.verify in caster.toml""#;

/// The directory under the git common dir that marks a known project (§4.3).
pub const COMMON_MARKER_DIR: &str = "caster";

/// How messages name the user config without disclosing a home path.
const USER_FILE_NAME: &str = "the user config (<config_dir>/caster/config.toml)";

/// A loaded project config and where it lives.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub cfg: ProjectConfig,
    /// The directory holding the `caster.toml` that was read; inside a lane, the worktree root.
    pub root: PathBuf,
    /// The main checkout's root.
    pub main_root: PathBuf,
    /// The `caster.toml` that was read. For [`Project::load_from_git`], the object read, `<sha>:caster.toml`.
    pub file: PathBuf,
}

impl Project {
    /// Walks up from `cwd` to the first directory with a `caster.toml`, then resolves the main root with
    /// `git rev-parse --git-common-dir`. No `caster.toml` up to the top of the git worktree holding `cwd` (or up
    /// to the filesystem root, outside git) is `CONFIG_MISSING`.
    ///
    /// The walk stops at the worktree's top (the first directory with a `.git`), so a lane worktree nested inside
    /// the main checkout never picks up the main checkout's file, and a repository cloned inside another never
    /// picks up the outer one's. Without git, or outside a repository, the main root is the root.
    pub fn discover(cwd: &Path) -> Result<Self, CasterError> {
        discover_with(cwd, &|_| {})
    }

    /// Loads one `caster.toml`, layered over the defaults of the preset its directory looks like. The main root
    /// is resolved without spawning git (the root itself outside a repository).
    pub fn load(file: &Path) -> Result<Self, CasterError> {
        let file = absolute(file);
        let root = file.parent().map(Path::to_path_buf).unwrap_or_else(|| file.clone());
        let text = read_config(&file)?;
        let cfg = parse_project(&text, &file.display().to_string(), &root)?;
        let main_root = match git_layout(&root) {
            Ok(Some(l)) => l.main_root,
            _ => root.clone(),
        };
        Ok(Self {
            cfg,
            root,
            main_root,
            file,
        })
    }

    /// The trusted config of architecture §4.3: the main root's `caster.toml` (or the integration worktree's, when
    /// `git.integration_worktree` is set), found without spawning git (the worktree's `.git` file, then `gitdir`,
    /// then `commondir`).
    ///
    /// A **known** project (a `caster.toml` at the main root or the worktree root, or `<git-common-dir>/caster/`)
    /// whose trusted config is missing or invalid is [`Trusted::KnownInvalid`], never an allow-all. Everything
    /// else is [`Trusted::NotAProject`]. A repository nested inside a linked worktree of a known project (one a
    /// lane made with `git init`, or a `.git` file pointing anywhere) never stands for itself: the outermost such
    /// worktree's project is the trusted one. [`Project::discover_trusted_for`] also counts the repositories the
    /// user config lists. This never fails: the `Result` is the frozen signature's.
    pub fn discover_trusted(cwd: &Path) -> Result<Trusted, CasterError> {
        Ok(trusted(cwd, None))
    }

    /// [`Project::discover_trusted`], where a repository listed in the user config's `[projects]` is also known.
    pub fn discover_trusted_for(cwd: &Path, user: &UserConfig) -> Result<Trusted, CasterError> {
        Ok(trusted(cwd, Some(user)))
    }

    /// `git show <rev>:caster.toml` in the main root. The revision is resolved to a commit first, so the config
    /// and [`Project::handle`]'s `IntegrationRef` name the same commit even if the branch moves.
    pub fn load_from_git(main_root: &Path, rev: &str) -> Result<Self, CasterError> {
        load_from_git_with(main_root, rev, &|_| {})
    }

    /// [`Project::load_from_git`] with every git call run under `env`: the caller's git environment, so a test
    /// reads the committed config under the hermetic environment of architecture §17.
    pub fn load_from_git_with(main_root: &Path, rev: &str, env: &dyn Fn(&mut Command)) -> Result<Self, CasterError> {
        load_from_git_with(main_root, rev, env)
    }

    /// The handle ops receive (architecture §7.3): this project with the ops dir `<ops.root>/<project.id>/`. The
    /// config source is `IntegrationRef` for a config read from git, `MainRoot` when the root is the main root,
    /// and `Worktree` otherwise.
    pub fn handle(&self, user: &UserConfig) -> ProjectHandle {
        let source = if let Some(sha) = git_object_sha(&self.file) {
            ConfigSource::IntegrationRef { sha }
        } else if same_path(&self.root, &self.main_root) {
            ConfigSource::MainRoot
        } else {
            ConfigSource::Worktree
        };
        let ops_dir = ops_root(user).join(&self.cfg.project.id);
        ProjectHandle::new(
            self.cfg.clone(),
            source,
            self.root.clone(),
            self.main_root.clone(),
            ops_dir,
        )
    }
}

/// The outcome of [`Project::discover_trusted`].
// Built once per invocation and matched at once; the shape is the one architecture §7.3 fixes. Boxing `Project`
// would retype a frozen variant (build plan §1.2).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Trusted {
    Project(Project),
    /// A known project whose trusted config is missing or invalid: hooks run the universal rules (§4.3).
    KnownInvalid {
        main_root: PathBuf,
        error: CasterError,
    },
    NotAProject,
}

/// Loads the user config from `explicit` (the `--config` flag or `CASTER_CONFIG`, passed by the caller), else
/// from [`user_config_path`]. A missing file gives the defaults and `None`. A project key in it is
/// `CONFIG_SCOPE`; a newer schema is `CONFIG_SCHEMA_NEWER`; anything unreadable is `CONFIG_INVALID`.
pub fn load_user(explicit: Option<&Path>) -> Result<(UserConfig, Option<PathBuf>), CasterError> {
    let Some(path) = explicit.map(Path::to_path_buf).or_else(user_config_path) else {
        return Ok((UserConfig::default(), None));
    };
    let text = match std::fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, format!("{}: not UTF-8 text", path.display())))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((UserConfig::default(), None)),
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot read {}: {}", path.display(), e.kind()),
            ));
        }
    };
    // The warnings are not printed here: this runs on every command, hook calls included. Lint CFG020 reports them.
    let (cfg, _warnings) = parse_user(&text, &path.display().to_string())?;
    Ok((cfg, Some(path)))
}

/// `<config_dir>/caster/config.toml` (architecture §4.2): `%APPDATA%\caster\config.toml` on Windows,
/// `~/.config/caster/config.toml` on Linux, `~/Library/Application Support/caster/config.toml` on macOS.
pub fn user_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("caster").join("config.toml"))
}

/// `ops.root` (with `~` expanded), or `<data_local_dir>/caster/ops` when it is empty.
pub fn ops_root(user: &UserConfig) -> PathBuf {
    let raw = user.ops.root.trim();
    if !raw.is_empty() {
        return caster_op::expand_home(raw, dirs::home_dir().as_deref()).unwrap_or_else(|| PathBuf::from(raw));
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("caster")
        .join("ops")
}

/// Every specialist's canon and exam, whether or not a config declares the specialist.
const SPECIALIST_DIRS: [&str; 2] = ["specialists/*/canon/**", "specialists/*/proof/**"];

/// The protected path globs: `guard.protected_paths` with every `{paths.<key>}` expanded, then
/// `specialists/*/canon/**` and `specialists/*/proof/**` (every directory under `specialists/`, configured or not),
/// each specialist's `specialists/<id>/canon/**` and `specialists/<id>/proof/**` and every `[proof]
/// instrument_paths` glob. The appended globs hold whatever `guard.protected_paths` says, an empty list included:
/// the locks on a specialist's canon, its proof and the instruments rest on them (docs/design/specialists.md §3.1,
/// §7.7). A pattern that expands into the ops dir (`@ops/`) or names an unknown key is dropped: the ops dir is
/// protected on its own, and [`validate`] reports the key.
pub fn protected_paths(cfg: &ProjectConfig) -> Vec<String> {
    let mut out: Vec<String> = cfg
        .guard
        .protected_paths
        .iter()
        .filter_map(|p| expand_paths(p, cfg).ok())
        .filter(|p| !p.starts_with("@ops/") && !p.trim().is_empty())
        .collect();
    // Every directory under `specialists/`, configured or not, as the merge's `CHARTER_SCOPE` reads them
    // ([`charter_scoped`]): no lane seeds the canon or exam of a specialist not hired yet.
    let mut appended: Vec<String> = SPECIALIST_DIRS.iter().map(|g| g.to_string()).collect();
    for id in cfg.specialists.keys() {
        // The ID is a table key, matched literally: a glob character in it never widens or breaks the pattern.
        let dir = format!("specialists/{}", globset::escape(id));
        appended.push(format!("{dir}/canon/**"));
        appended.push(format!("{dir}/proof/**"));
    }
    // Trimmed, so the merge's matcher and the policy's read the same glob; [`validate`] refuses an instrument glob
    // that is empty, absolute, in the ops dir or outside the repository.
    appended.extend(cfg.proof.instrument_paths.iter().map(|p| p.trim().to_string()));
    for p in appended {
        if !p.starts_with("@ops/") && !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The path globs only a specialist's charter `S` slice may change, the scope of the merge's `CHARTER_SCOPE`
/// (docs/design/specialists.md §7.5, §7.7 lock 2, R-SPEC-01): `specialists/*/canon/**` and `specialists/*/proof/**`
/// for every directory under `specialists/`, configured or not (so no slice seeds the judge of a specialist the
/// owner has not hired yet); the bare `specialists`, `specialists/*`, `specialists/*/canon` and
/// `specialists/*/proof` (a file or a symbolic link there takes a directory's place, and could point a specialist's
/// directory at other content); each configured specialist's directories as [`protected_paths`] writes them; and
/// every `[proof] instrument_paths` glob. Which of them a slice may change is [`charter_exempt`]'s, the hooks'
/// exemption.
pub fn charter_scoped(cfg: &ProjectConfig) -> Vec<String> {
    let mut out: Vec<String> = vec!["specialists".to_string(), "specialists/*".to_string()];
    out.extend(
        ["canon", "proof"]
            .iter()
            .flat_map(|d| [format!("specialists/*/{d}/**"), format!("specialists/*/{d}")]),
    );
    for id in cfg.specialists.keys() {
        let dir = format!("specialists/{}", globset::escape(id));
        out.push(format!("{dir}/canon/**"));
        out.push(format!("{dir}/proof/**"));
    }
    out.extend(
        cfg.proof
            .instrument_paths
            .iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty() && !p.starts_with("@ops/")),
    );
    out
}

/// [`charter_scoped`] as one matcher, the merge's reading of it: `*` stays inside one directory, `**` crosses them,
/// a leading `./` is dropped, case is ignored, and each path is read as Windows reads it ([`windows_reading`]). The
/// merge's `CHARTER_SCOPE` refuses by it, and the owner's Allow binds to the refused commit for exactly the paths it
/// holds (a specialist's directory and the instrument paths, docs/design/specialists.md §9.3), so the two never
/// disagree on which paths those are.
#[derive(Debug, Clone)]
pub struct CharterScope {
    scope: PathScope,
}

impl CharterScope {
    /// The scope of `cfg`. `CONFIG_INVALID` when an instrument glob does not compile.
    pub fn of(cfg: &ProjectConfig) -> Result<Self, CasterError> {
        let scope = PathScope::new(&charter_scoped(cfg)).map_err(|p| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("proof.instrument_paths: {p:?} is not a valid glob"),
            )
        })?;
        Ok(Self { scope })
    }

    /// `path` (`/` or `\` separated) as Windows reads it, when that reading is in the scope.
    pub fn reading(&self, path: &str) -> Option<String> {
        self.scope.reading(path)
    }

    /// Whether `path` is in the scope, read as Windows reads it.
    pub fn holds(&self, path: &str) -> bool {
        self.scope.holds(path)
    }
}

/// Path globs matched as [`CharterScope`] matches them, so that a set of trusted paths elsewhere (the proof trees'
/// trusted overlay, docs/design/specialists.md §7.3 step 4) never disagrees with the merge on which paths it holds:
/// `*` stays inside one directory, `**` crosses them, a leading `./` is dropped, case is ignored, and each path is
/// read as Windows reads it ([`windows_reading`]).
#[derive(Debug, Clone)]
pub struct PathScope {
    set: globset::GlobSet,
}

impl PathScope {
    /// The scope of these globs; the first one that does not compile is the error.
    pub fn new<S: AsRef<str>>(globs: &[S]) -> Result<Self, String> {
        let mut set = globset::GlobSetBuilder::new();
        for p in globs {
            let p = p.as_ref();
            let glob = globset::GlobBuilder::new(p.trim().trim_start_matches("./"))
                .literal_separator(true)
                .case_insensitive(true)
                .build()
                .map_err(|_| p.to_string())?;
            set.add(glob);
        }
        let set = set
            .build()
            .map_err(|_| "the globs do not compile together".to_string())?;
        Ok(Self { set })
    }

    /// `path` (`/` or `\` separated) as Windows reads it, when that reading is in the scope.
    pub fn reading(&self, path: &str) -> Option<String> {
        let read = windows_reading(&path.replace('\\', "/"));
        self.set.is_match(&read).then_some(read)
    }

    /// Whether `path` is in the scope, read as Windows reads it.
    pub fn holds(&self, path: &str) -> bool {
        self.reading(path).is_some()
    }
}

/// `path` (`/`-separated) as Windows reads it, for the charter scope: each component without its trailing dots and
/// spaces and without an NTFS stream suffix (`canon.`, `canon `, `canon::$DATA` are `canon`), and a first component
/// that is an 8.3 short name `specialists` may have (`SPECIA~1`) as `specialists`. Git for Windows refuses most of
/// these spellings at checkout, but a refusal no Allow lifts does not rest on that; `merge finish` also sees the real
/// path an alias wrote. A component that would read as nothing stays as it is. Case is kept.
pub fn windows_reading(path: &str) -> String {
    path.split('/')
        .enumerate()
        .map(|(n, c)| {
            let read = c.split(':').next().unwrap_or("").trim_end_matches(['.', ' ']);
            let lower = read.to_ascii_lowercase();
            let short = lower
                .strip_prefix("specia~")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            if n == 0 && short {
                "specialists"
            } else if read.is_empty() {
                c
            } else {
                read
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The exemption of a charter step (docs/design/specialists.md §9.3, §7.7 lock 1): when `slice` is a charter `S`
/// slice, `<TRACK>0-S<n>` of the project's `[ids]` grammar whose track is the `charter` of the one specialist
/// [`specialist_of`] gives it, that specialist's ID and the protected globs its lane and fixer may change, for
/// `PolicySpec.protected_exempt`: `specialists/<id>/canon/**` but the owner's notes, and `specialists/<id>/proof/**`,
/// written as [`protected_paths`] writes them. The notes (`canon/notes.md`, which the engine writes) go back out by a
/// `!` glob that ignores case and takes any suffix (`notes.md.`, `notes.md::$DATA`, `NOTES.md`): a name Windows or a
/// case-insensitive file system reads as `notes.md` never passes for another file.
///
/// The Head (`head`) also gets each `[proof] instrument_paths` glob that provably names no path under `specialists/`
/// ([`instrument_outside_specialists`]: no `..`, and a first segment that is a plain ASCII name other than
/// `specialists`), so no instrument glob, however broad (`**`, `*/x`, `{a,specialists}/**`), reaches a specialist's
/// directory; and then `!` globs for caster's own process paths among the built-in protected ones (the config, the
/// `.caster` dir and the hooks dir, the Claude Code settings and plugin, the workflows, the git attributes and
/// modules, AGENTS.md and CLAUDE.md, the briefs, plan, status, decisions and reviews), which no instrument is, so an
/// instrument glob that names one (`*.toml`, `docs/**`) never exempts it. An instrument glob left out stays protected;
/// an owner's own `guard.protected_paths` entry an instrument glob names is the owner's config, and the merge still
/// refuses it without the owner's Allow.
///
/// `None` for every other slice: a trial `T<n>`, a control `C<n>`, the bare track, another step, a charter track no
/// specialist charters, an ID outside the grammar or a grammar that does not compile. The shape is not enough on its
/// own: the hooks also require the slice's `charter.opened` record, which only an owner act writes.
pub fn charter_exempt<'a>(cfg: &'a ProjectConfig, slice: &str) -> Option<(&'a str, Vec<String>)> {
    let grammar = IdGrammar::from_cfg(&cfg.ids).ok()?;
    let track = grammar.charter_track_id(slice)?;
    // `charter_track_id` takes no step or `S<n>`: the bare track is no step of the directory.
    grammar.parse(slice)?.step.as_ref()?;
    let id = specialist_of(cfg, slice)?;
    let section = cfg.specialists.get(id)?;
    if section.charter.trim() != track {
        return None;
    }
    let dir = format!("specialists/{}", globset::escape(id));
    let mut globs = vec![
        format!("{dir}/canon/**"),
        format!("!{dir}/canon/{}*", any_case("notes.md")),
        format!("{dir}/proof/**"),
    ];
    if id == crate::owner::HEAD {
        let instruments: Vec<String> = cfg
            .proof
            .instrument_paths
            .iter()
            .map(|g| g.trim())
            .filter(|g| instrument_outside_specialists(g))
            .map(str::to_string)
            .collect();
        if !instruments.is_empty() {
            globs.extend(instruments);
            let hooks = cfg.git.hooks_path.trim().trim_end_matches(['/', '\\']);
            let process = caster_contracts::config::GuardSection::default()
                .protected_paths
                .into_iter()
                // The specialists' directories are above; `tools/proof/**` is the instruments' usual home.
                .filter(|p| !p.starts_with("specialists/") && p != "tools/proof/**")
                .filter_map(|p| expand_paths(&p, cfg).ok())
                .chain((!hooks.is_empty()).then(|| format!("{hooks}/**")))
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty() && !p.starts_with("@ops/"));
            for p in process {
                let p = format!("!{p}");
                if !globs.contains(&p) {
                    globs.push(p);
                }
            }
        }
    }
    Some((id, globs))
}

/// A glob that matches `name` in any ASCII case: each letter as a class of its two cases.
fn any_case(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
            } else {
                globset::escape(&c.to_string())
            }
        })
        .collect()
}

/// Whether an instrument glob provably names no path under `specialists/`: no `..` segment, and its first segment
/// (after `./`, with `\` read as `/`) is ASCII, holds no glob metacharacter, no `~` (a Windows short name), does not
/// end in `.` or a space (Windows drops them), and is not `specialists` in any case. Not a `!` glob (an exempt set
/// would read it as an exclusion), not `@ops/`, not absolute, not empty.
fn instrument_outside_specialists(g: &str) -> bool {
    if g.is_empty() || g.starts_with('!') || g.starts_with("@ops/") {
        return false;
    }
    let g = g.replace('\\', "/");
    if g.starts_with('/') || g.contains(':') || g.split('/').any(|s| s == "..") {
        return false;
    }
    g.split('/').find(|s| !s.is_empty() && *s != ".").is_some_and(|first| {
        first.is_ascii()
            && !first.contains(['*', '?', '[', ']', '{', '}', '!', '~'])
            && !first.ends_with(['.', ' '])
            && !first.eq_ignore_ascii_case("specialists")
    })
}

/// `{paths.<key>}` expanded, or the unknown key.
fn expand_paths(pattern: &str, cfg: &ProjectConfig) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find("{paths.") {
        out.push_str(&rest[..open]);
        let after = &rest[open + "{paths.".len()..];
        let close = after.find('}').ok_or_else(|| format!("{{paths.{after}"))?;
        let key = &after[..close];
        let value = path_value(cfg, key).ok_or_else(|| format!("paths.{key}"))?;
        out.push_str(value.trim_end_matches('/'));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn path_value<'a>(cfg: &'a ProjectConfig, key: &str) -> Option<&'a str> {
    let p = &cfg.paths;
    Some(match key {
        "briefs" => &p.briefs,
        "plan" => &p.plan,
        "status" => &p.status,
        "decisions" => &p.decisions,
        "reviews" => &p.reviews,
        "methodology" => &p.methodology,
        "pipeline_log" => &p.pipeline_log,
        "questions" => &p.questions,
        "scratch" => &p.scratch,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Validation.

fn finding(id: &str, key: &str, level: FindingLevel, message: impl Into<String>) -> ConfigFinding {
    let mut f = ConfigFinding::default();
    f.id = id.into();
    f.key = key.into();
    f.level = level;
    f.message = message.into();
    f
}

/// The `CFG` findings of a project config (the table in the module docs).
pub fn validate(p: &ProjectConfig) -> Vec<ConfigFinding> {
    use FindingLevel::{Error, Warn};
    let mut out: Vec<ConfigFinding> = Vec::new();
    let mut add = |id: &str, key: &str, level: FindingLevel, msg: String| out.push(finding(id, key, level, msg));

    if p.schema > CONFIG_SCHEMA_MAX {
        add(
            "CFG003",
            "schema",
            Error,
            format!(
                "schema {} is newer than this caster reads ({CONFIG_SCHEMA_MAX}); run `caster config migrate --plan`",
                p.schema
            ),
        );
    } else if p.schema == 0 {
        add(
            "CFG003",
            "schema",
            Error,
            format!("schema must be {}", schemas_read(ConfigFile::Project)),
        );
    } else if p.schema < p.schema_needed() {
        add(
            "CFG003",
            "schema",
            Error,
            format!(
                "schema {} cannot hold [specialists] or [proof]: set schema = {}, so a caster that cannot read them \
                 refuses the file instead of dropping them and their protection; run `caster config migrate --plan`",
                p.schema,
                p.schema_needed()
            ),
        );
    }

    let id = p.project.id.trim();
    if id.is_empty() {
        add("CFG001", "project.id", Error, "project.id is required".into());
    } else if !is_slug(id) {
        add(
            "CFG006",
            "project.id",
            Error,
            format!("{id:?} is not a slug: use letters, digits, '.', '_' and '-' (at most 64), starting alphanumeric"),
        );
    }
    // `init` on a repository with no known toolchain writes `verify = ""` for the owner to fill: the file loads,
    // and the gate (its hook and `gate run`) refuses every commit until a command is set.
    if p.gate.verify.is_empty() {
        add(
            "CFG001",
            "gate.verify",
            Warn,
            "gate.verify is not set: the gate refuses every commit until it is; set it, then run `caster gate install`"
                .into(),
        );
    }

    let lang = p.project.owner_language.trim();
    if !crate::locale::is_known(lang) {
        add(
            "CFG007",
            "project.owner_language",
            Warn,
            format!("{lang:?} is not a known locale (en, pt-BR, legacy, custom); en is used"),
        );
    } else if lang.eq_ignore_ascii_case("custom") && p.questions.is_none() {
        add(
            "CFG007",
            "questions",
            Warn,
            "owner_language is custom but [questions] is missing; the en markers are used".into(),
        );
    }
    if p.questions.is_some() && !lang.eq_ignore_ascii_case("custom") {
        add(
            "CFG007",
            "questions",
            Warn,
            "[questions] is used only with owner_language = \"custom\"".into(),
        );
    }

    match IdGrammar::from_cfg(&p.ids) {
        Err(e) => add("CFG004", &key_of(&e, "ids"), Error, message_of(&e)),
        Ok(g) => {
            if let Err(e) = Conventions::from_cfg(&p.commits, &g) {
                add("CFG005", &key_of(&e, "commits"), Error, message_of(&e));
            }
        }
    }

    // Regexes.
    if !p.git.remote_url.trim().is_empty()
        && let Err(e) = regex::Regex::new(&p.git.remote_url)
    {
        add("CFG008", "git.remote_url", Error, regex_message(&e));
    }
    for (i, r) in p.policy.deny_bash.iter().enumerate() {
        let key = format!("policy.deny_bash[{i}]");
        if r.pattern.trim().is_empty() {
            add(
                "CFG008",
                &format!("{key}.pattern"),
                Error,
                "the pattern is empty".into(),
            );
        } else if let Err(e) = regex::Regex::new(&r.pattern) {
            add("CFG008", &format!("{key}.pattern"), Error, regex_message(&e));
        }
        if let Some(u) = r.unless.as_deref()
            && let Err(e) = regex::Regex::new(u)
        {
            add("CFG008", &format!("{key}.unless"), Error, regex_message(&e));
        }
        if r.reason.trim().is_empty() {
            add(
                "CFG008",
                &format!("{key}.reason"),
                Error,
                "every project rule needs a reason".into(),
            );
        }
    }

    // Globs.
    let globs = |key: String, items: &[String], add: &mut dyn FnMut(&str, &str, FindingLevel, String)| {
        for g in items {
            if g.trim().is_empty() {
                add("CFG009", &key, Error, "an entry is empty".into());
            } else if let Err(e) = globset::Glob::new(g) {
                add(
                    "CFG009",
                    &key,
                    Error,
                    format!("{g:?} is not a valid glob: {}", e.kind()),
                );
            }
        }
    };
    globs("git.protected".into(), &p.git.protected, &mut add);
    globs("gate.fast_paths".into(), &p.gate.fast_paths, &mut add);
    globs("policy.secret_paths".into(), &p.policy.secret_paths, &mut add);
    let lane_globs: Vec<String> = p.git.lane_branch_globs.iter().map(|g| g.glob.clone()).collect();
    globs("git.lane_branch_globs".into(), &lane_globs, &mut add);
    let mut expanded = Vec::new();
    for raw in &p.guard.protected_paths {
        match expand_paths(raw, p) {
            Ok(x) => expanded.push(x),
            Err(k) => add(
                "CFG010",
                "guard.protected_paths",
                Error,
                format!("{raw:?} names {{{k}}}, which is not a [paths] key"),
            ),
        }
    }
    globs("guard.protected_paths".into(), &expanded, &mut add);
    // An instrument glob that does not compile, or names no path of the repository, would protect nothing: the
    // error drops the whole config to the built-in defaults, which protect `tools/proof/**`, and the merge refuses
    // to run on it.
    globs("proof.instrument_paths".into(), &p.proof.instrument_paths, &mut add);
    for g in &p.proof.instrument_paths {
        let g = g.trim();
        if !g.is_empty() && (g.starts_with("@ops/") || !is_inside(g)) {
            add(
                "CFG009",
                "proof.instrument_paths",
                Error,
                format!("{g:?} must be a glob relative to the repository, outside the ops dir"),
            );
        }
    }

    // Counts and times.
    let specialist_counts: Vec<(String, u32)> = p
        .specialists
        .iter()
        .map(|(id, s)| (format!("specialists.{id}.max_parallel"), s.max_parallel))
        .collect();
    for (key, v) in [
        ("gate.timeout_min", p.gate.timeout_min),
        ("lane.report_max_lines", p.lane.report_max_lines),
        ("lane.max_parallel", p.lane.max_parallel),
        ("brief.max_words", p.brief.max_words),
        ("review.scale", p.review.scale),
        ("review.max_findings", p.review.max_findings),
        ("orchestrator.max_read_lines", p.orchestrator.max_read_lines),
        ("proof.evidence_cap_mb", p.proof.evidence_cap_mb),
        ("proof.max_jobs", p.proof.max_jobs),
    ]
    .into_iter()
    .chain(specialist_counts.iter().map(|(k, v)| (k.as_str(), *v)))
    {
        if v == 0 {
            add("CFG011", key, Error, format!("{key} must be at least 1"));
        }
    }
    // Git names.
    for (key, v) in [
        ("git.remote", &p.git.remote),
        ("git.integration_branch", &p.git.integration_branch),
        ("git.hooks_path", &p.git.hooks_path),
    ] {
        let v = v.trim();
        if v.is_empty() {
            add("CFG012", key, Error, format!("{key} must not be empty"));
        } else if v.chars().any(|c| c.is_whitespace() || c.is_control()) || v.starts_with('-') {
            add("CFG012", key, Error, format!("{v:?} is not a valid name"));
        }
    }
    if p.git.push_refs.iter().all(|r| r.trim().is_empty()) {
        add("CFG013", "git.push_refs", Warn, "no branch can be pushed".into());
    }

    // Paths.
    for key in [
        "briefs",
        "plan",
        "status",
        "decisions",
        "reviews",
        "methodology",
        "pipeline_log",
        "questions",
        "scratch",
    ] {
        let v = path_value(p, key).unwrap_or("").trim();
        let full = format!("paths.{key}");
        if v.is_empty() {
            add("CFG014", &full, Error, format!("{full} must not be empty"));
            continue;
        }
        let rel = v.strip_prefix("@ops/").unwrap_or(v);
        if !is_inside(rel) {
            add(
                "CFG014",
                &full,
                Error,
                format!("{v:?} must be relative to the repository (or start with @ops/) and must not leave it"),
            );
        }
    }
    if !p.paths.scratch.contains("{id}") {
        add(
            "CFG014",
            "paths.scratch",
            Error,
            "must contain {id}, so that two lanes never share a scratch dir".into(),
        );
    }

    // Owner gates.
    let mut names: Vec<&str> = Vec::new();
    for (i, g) in p.owner_gates.iter().enumerate() {
        let key = format!("owner_gates[{i}]");
        let name = g.name.trim();
        if name.is_empty() {
            add(
                "CFG015",
                &format!("{key}.name"),
                Error,
                "an owner gate needs a name".into(),
            );
        } else if names.contains(&name) {
            add(
                "CFG015",
                &format!("{key}.name"),
                Error,
                format!("{name:?} is used twice"),
            );
        } else {
            names.push(name);
        }
        if g.covers.is_empty() {
            add(
                "CFG015",
                &format!("{key}.covers"),
                Error,
                "an owner gate covers at least one ID glob".into(),
            );
        }
        globs(format!("{key}.covers"), &g.covers, &mut add);
    }

    // Roles.
    for (role, m) in [
        ("orchestrator", &p.roles.orchestrator),
        ("lane", &p.roles.lane),
        ("fixer", &p.roles.fixer),
        ("reviewer", &p.roles.reviewer),
        ("brief_writer", &p.roles.brief_writer),
        ("merger", &p.roles.merger),
        ("scribe", &p.roles.scribe),
        ("digest", &p.roles.digest),
        ("planner", &p.roles.planner),
        ("decider", &p.roles.decider),
    ] {
        if m.model.trim().is_empty() {
            add(
                "CFG016",
                &format!("roles.{role}.model"),
                Warn,
                "no model: the client's default is used".into(),
            );
        }
        if let Some(e) = m.effort.as_deref()
            && !matches!(e.trim(), "low" | "medium" | "high" | "xhigh" | "max")
        {
            add(
                "CFG016",
                &format!("roles.{role}.effort"),
                Warn,
                format!("{e:?} is not one of low, medium, high, xhigh, max"),
            );
        }
        for (limit, v) in [("max_turns", m.max_turns), ("timeout_min", m.timeout_min)] {
            if v == 0 {
                let key = format!("roles.{role}.{limit}");
                add("CFG011", &key, Error, format!("{key} must be at least 1"));
            }
        }
    }

    // Lists the method relies on.
    if p.brief.sections.is_empty() {
        add(
            "CFG017",
            "brief.sections",
            Warn,
            "no sections: the brief lint checks nothing".into(),
        );
    }
    if p.review.lenses.is_empty() {
        add(
            "CFG017",
            "review.lenses",
            Warn,
            "no lenses: reviews have nothing to score".into(),
        );
    }

    specialists::check(p, &mut out);
    out
}

fn is_slug(s: &str) -> bool {
    s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A relative path that stays inside its root.
fn is_inside(p: &str) -> bool {
    let p = p.replace('\\', "/");
    if p.starts_with('/') || Path::new(&p).is_absolute() || p.chars().nth(1) == Some(':') {
        return false;
    }
    let mut depth: i32 = 0;
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => depth += 1,
        }
    }
    true
}

fn regex_message(e: &regex::Error) -> String {
    let text = e.to_string();
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    format!("does not compile: {last}")
}

/// The key a `CONFIG_INVALID` message starts with (`ids.track: ...`).
fn key_of(e: &CasterError, fallback: &str) -> String {
    e.message
        .split_once(": ")
        .map(|(k, _)| k.to_string())
        .filter(|k| !k.contains(' '))
        .unwrap_or_else(|| fallback.to_string())
}

fn message_of(e: &CasterError) -> String {
    e.message
        .split_once(": ")
        .filter(|(k, _)| !k.contains(' '))
        .map(|(_, m)| m.to_string())
        .unwrap_or_else(|| e.message.clone())
}

// ---------------------------------------------------------------------------------------------------------------
// Scope.

/// `CONFIG_SCOPE` findings (`CFG002`): user-only keys in `caster.toml` and project-only keys in the user config.
/// The user config's `[projects.<id>]` holds machine facts only.
pub fn scope_check(raw_project: &toml::Table, raw_user: &toml::Table) -> Vec<ConfigFinding> {
    let mut out = Vec::new();
    for (k, _) in raw_project {
        if is_top(k, ConfigFile::User) && !is_top(k, ConfigFile::Project) {
            out.push(scope_finding(k, ConfigFile::User));
        }
    }
    for (k, v) in raw_user {
        if k == "projects" {
            if let toml::Value::Table(entries) = v {
                for (id, entry) in entries {
                    if let toml::Value::Table(fields) = entry {
                        for f in fields.keys() {
                            // `orchestrator` is both a `[projects.<id>]` machine fact and a caster.toml section:
                            // a field the key table knows for the entry is never out of scope.
                            if is_top(f, ConfigFile::Project) && f != "schema" && !is_user_project_field(f) {
                                out.push(scope_finding(&format!("projects.{id}.{f}"), ConfigFile::Project));
                            }
                        }
                    }
                }
            }
        } else if is_top(k, ConfigFile::Project) && !is_top(k, ConfigFile::User) {
            out.push(scope_finding(k, ConfigFile::Project));
        }
    }
    out
}

fn scope_finding(key: &str, owner: ConfigFile) -> ConfigFinding {
    let message = match owner {
        ConfigFile::User => format!("`{key}` is a machine fact: it belongs in {USER_FILE_NAME}, not in caster.toml"),
        _ => format!("`{key}` is a project process fact: it belongs in caster.toml, not in {USER_FILE_NAME}"),
    };
    let mut f = finding("CFG002", key, FindingLevel::Error, message);
    f.owner = Some(owner);
    f
}

/// Whether `k` is a top-level key of `file` in the key table.
fn is_top(k: &str, file: ConfigFile) -> bool {
    ROWS.iter().any(|r| r.file == file && r.key == k)
}

fn is_user_project_field(f: &str) -> bool {
    ROWS.iter()
        .any(|r| r.file == ConfigFile::User && r.key.strip_prefix("projects.<id>.") == Some(f))
}

/// `CFG020` warnings: keys of `raw` that the key table does not know for `file`. Keys in the wrong file are
/// [`scope_check`]'s, and are not repeated here.
pub fn unknown_keys(raw: &toml::Table, file: ConfigFile) -> Vec<ConfigFinding> {
    let (project, user) = match file {
        ConfigFile::User => (toml::Table::new(), raw.clone()),
        _ => (raw.clone(), toml::Table::new()),
    };
    let scoped: Vec<String> = scope_check(&project, &user).into_iter().map(|f| f.key).collect();
    let mut out = Vec::new();
    walk(raw, file, &mut Vec::new(), &mut Vec::new(), &scoped, &mut out);
    out
}

fn walk(
    table: &toml::Table,
    file: ConfigFile,
    pattern: &mut Vec<String>,
    shown: &mut Vec<String>,
    scoped: &[String],
    out: &mut Vec<ConfigFinding>,
) {
    for (k, v) in table {
        pattern.push(k.clone());
        shown.push(k.clone());
        let key = shown.join(".");
        let covered = scoped.iter().any(|s| key == *s || key.starts_with(&format!("{s}.")));
        match find_row(pattern, Some(file)) {
            _ if covered => {}
            None => out.push(finding(
                "CFG020",
                &key,
                FindingLevel::Warn,
                format!("`{key}` is not a key caster knows; check the spelling with `caster config explain`"),
            )),
            Some((row, _)) => match (row.kind, v) {
                (Kind::Section | Kind::Map, toml::Value::Table(t)) => walk(t, file, pattern, shown, scoped, out),
                (Kind::List, toml::Value::Array(items)) => {
                    let (lp, ls) = (pattern.pop().unwrap_or_default(), shown.pop().unwrap_or_default());
                    for (i, item) in items.iter().enumerate() {
                        if let toml::Value::Table(t) = item {
                            pattern.push(format!("{lp}[]"));
                            shown.push(format!("{ls}[{i}]"));
                            walk(t, file, pattern, shown, scoped, out);
                            pattern.pop();
                            shown.pop();
                        }
                    }
                    pattern.push(lp);
                    shown.push(ls);
                }
                _ => {}
            },
        }
        pattern.pop();
        shown.pop();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Lint: every finding of one file's text, for `config validate` and `doctor`.

/// Every finding of a `caster.toml` text: syntax and types, schema, scope, required keys, unknown keys and
/// [`validate`]. `root` selects the preset whose defaults lie under the file; `None` uses the generic preset.
pub fn lint_project(text: &str, root: Option<&Path>) -> Vec<ConfigFinding> {
    let raw: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return vec![toml_finding("caster.toml", text, &e)],
    };
    let mut out = scope_check(&raw, &toml::Table::new());
    out.extend(unknown_keys(&raw, ConfigFile::Project));
    if raw.get("schema").is_none() {
        out.push(finding(
            "CFG001",
            "schema",
            FindingLevel::Error,
            "schema is required (schema = 1)",
        ));
    }
    if !has_verify(&raw) {
        out.push(finding(
            "CFG001",
            "gate.verify",
            FindingLevel::Error,
            "gate.verify is required",
        ));
    }
    match toml::from_str::<ProjectConfig>(text) {
        Ok(mut cfg) => {
            apply_preset(&mut cfg, &raw, root.map_or(Preset::Generic, detect_preset));
            for f in validate(&cfg) {
                if !out.iter().any(|o| o.id == f.id && o.key == f.key) {
                    out.push(f);
                }
            }
        }
        Err(e) => out.push(toml_finding("caster.toml", text, &e)),
    }
    out
}

/// Every finding of a user config text: syntax and types, schema, scope and unknown keys.
pub fn lint_user(text: &str) -> Vec<ConfigFinding> {
    let raw: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return vec![toml_finding("config.toml", text, &e)],
    };
    let mut out = scope_check(&toml::Table::new(), &raw);
    out.extend(unknown_keys(&raw, ConfigFile::User));
    if let Some(n) = raw.get("schema").and_then(toml::Value::as_integer)
        && n != i64::from(CONFIG_SCHEMA)
    {
        out.push(finding(
            "CFG003",
            "schema",
            FindingLevel::Error,
            format!("schema {n} is not one this caster reads ({CONFIG_SCHEMA})"),
        ));
    }
    if let Err(e) = toml::from_str::<UserConfig>(text) {
        out.push(toml_finding("config.toml", text, &e));
    }
    out
}

fn toml_finding(origin: &str, text: &str, e: &toml::de::Error) -> ConfigFinding {
    finding("CFG001", "", FindingLevel::Error, toml_message(origin, text, e))
}

/// `<origin>:<line>:<col>: <message>`, without the source excerpt.
fn toml_message(origin: &str, text: &str, e: &toml::de::Error) -> String {
    let msg = e.message().trim().to_string();
    match e.span() {
        Some(span) => {
            let before = text.get(..span.start).unwrap_or(text);
            let line = before.matches('\n').count() + 1;
            let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            format!("{origin}:{line}:{col}: {msg}")
        }
        None => format!("{origin}: {msg}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Parsing.

fn read_config(file: &Path) -> Result<String, CasterError> {
    match std::fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, format!("{}: not UTF-8 text", file.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(CasterError::new(
            ErrorCode::ConfigMissing,
            format!("{} does not exist", file.display()),
        )
        .with_run("caster init")),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot read {}: {}", file.display(), e.kind()),
        )),
    }
}

fn config_invalid(msg: String) -> CasterError {
    CasterError::new(ErrorCode::ConfigInvalid, msg).with_run("caster config validate")
}

/// The newest schema of a file this caster reads: `caster.toml` goes up to [`CONFIG_SCHEMA_MAX`], the user config
/// stays at [`CONFIG_SCHEMA`].
fn schema_max(file: ConfigFile) -> u32 {
    match file {
        ConfigFile::User => CONFIG_SCHEMA,
        _ => CONFIG_SCHEMA_MAX,
    }
}

/// The schemas a file may say, for messages: `1`, or `1 or 2`.
fn schemas_read(file: ConfigFile) -> String {
    (CONFIG_SCHEMA..=schema_max(file))
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(" or ")
}

/// The schema check of either file: newer is `CONFIG_SCHEMA_NEWER`; missing is `CONFIG_INVALID` for the project
/// file and schema 1 for the user config. Whether a project file's schema holds its tables is [`validate`]'s.
fn check_schema(raw: &toml::Table, origin: &str, file: ConfigFile) -> Result<(), CasterError> {
    let max = i64::from(schema_max(file));
    match raw.get("schema") {
        None if file == ConfigFile::User => Ok(()),
        None => Err(config_invalid(format!(
            "{origin}: schema is required (schema = {CONFIG_SCHEMA})"
        ))),
        Some(v) => match v.as_integer() {
            Some(n) if (i64::from(CONFIG_SCHEMA)..=max).contains(&n) => Ok(()),
            Some(n) if n > max => Err(CasterError::new(
                ErrorCode::ConfigSchemaNewer,
                format!("{origin}: schema {n} is newer than this caster reads ({max})"),
            )
            .with_run("caster config migrate --plan")),
            _ => Err(config_invalid(format!(
                "{origin}: schema must be {}",
                schemas_read(file)
            ))),
        },
    }
}

fn scope_error(origin: &str, f: &ConfigFinding) -> CasterError {
    CasterError::new(ErrorCode::ConfigScope, format!("{origin}: {}", f.message))
        .with_run(&format!("caster config explain {}", f.key))
}

/// Whether the file sets `gate.verify`: a command or a list of steps, possibly still empty (an empty one loads
/// with a [`validate`] warning; a missing one is an error, as architecture §4.1 makes it required).
fn has_verify(raw: &toml::Table) -> bool {
    matches!(
        raw.get("gate").and_then(|g| g.get("verify")),
        Some(toml::Value::String(_) | toml::Value::Array(_))
    )
}

fn parse_project(text: &str, origin: &str, root: &Path) -> Result<ProjectConfig, CasterError> {
    let raw: toml::Table = text
        .parse()
        .map_err(|e| config_invalid(toml_message(origin, text, &e)))?;
    check_schema(&raw, origin, ConfigFile::Project)?;
    if let Some(f) = scope_check(&raw, &toml::Table::new()).first() {
        return Err(scope_error(origin, f));
    }
    let id = raw
        .get("project")
        .and_then(|p| p.get("id"))
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    if id.trim().is_empty() {
        return Err(config_invalid(format!("{origin}: project.id is required")));
    }
    if !has_verify(&raw) {
        return Err(config_invalid(format!("{origin}: gate.verify is required")));
    }
    let mut cfg: ProjectConfig = toml::from_str(text).map_err(|e| config_invalid(toml_message(origin, text, &e)))?;
    apply_preset(&mut cfg, &raw, detect_preset(root));
    let errors: Vec<ConfigFinding> = validate(&cfg)
        .into_iter()
        .filter(|f| f.level == FindingLevel::Error)
        .collect();
    if let Some(f) = errors.first() {
        let more = match errors.len() {
            1 => String::new(),
            n => format!(" (and {} more)", n - 1),
        };
        let run = match f.id.as_str() {
            "CFG003" => "caster config migrate --plan".to_string(),
            _ => format!("caster config explain {}", f.key),
        };
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("{origin}: {} {}: {}{more}", f.id, f.key, f.message),
        )
        .with_run(&run));
    }
    Ok(cfg)
}

/// Fills the preset's `gate.fast` and `lane.setup` where the file leaves them out.
fn apply_preset(cfg: &mut ProjectConfig, raw: &toml::Table, p: Preset) {
    let has = |section: &str, key: &str| raw.get(section).and_then(|s| s.get(key)).is_some();
    let defaults = preset(p, &cfg.project.id);
    if !has("gate", "fast") {
        cfg.gate.fast = defaults.gate.fast;
    }
    if !has("lane", "setup") {
        cfg.lane.setup = defaults.lane.setup;
    }
}

fn parse_user(text: &str, origin: &str) -> Result<(UserConfig, Vec<String>), CasterError> {
    let raw: toml::Table = text
        .parse()
        .map_err(|e| config_invalid(toml_message(origin, text, &e)))?;
    check_schema(&raw, origin, ConfigFile::User)?;
    if let Some(f) = scope_check(&toml::Table::new(), &raw).first() {
        return Err(scope_error(origin, f));
    }
    let warnings = raw
        .contains_key("cockpit")
        .then(|| format!("{origin}: [cockpit] is no longer used; remove that section"))
        .into_iter()
        .collect();
    let mut cfg: UserConfig = toml::from_str(text).map_err(|e| config_invalid(toml_message(origin, text, &e)))?;
    let defaults = UserConfig::default();
    for (k, v) in defaults.budget {
        cfg.budget.entry(k).or_insert(v);
    }
    for (k, v) in defaults.cost_weights {
        cfg.cost_weights.entry(k).or_insert(v);
    }
    Ok((cfg, warnings))
}

// ---------------------------------------------------------------------------------------------------------------
// Discovery.

fn absolute(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    clean(&abs)
}

/// `.` and `..` removed lexically.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// The nearest `caster.toml` from `start` up, stopping at the top of the git worktree (a directory with `.git`).
fn find_project_file(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let f = dir.join(PROJECT_FILE);
        if f.is_file() {
            return Some(f);
        }
        if dir.join(".git").exists() {
            return None;
        }
    }
    None
}

pub(crate) fn discover_with(cwd: &Path, env: &dyn Fn(&mut Command)) -> Result<Project, CasterError> {
    let start = absolute(cwd);
    let Some(file) = find_project_file(&start) else {
        return Err(CasterError::new(
            ErrorCode::ConfigMissing,
            format!("no {PROJECT_FILE} in {} or above it", start.display()),
        )
        .with_run("caster init"));
    };
    let mut p = Project::load(&file)?;
    if let Some(main) = git_main_root(&p.root, env) {
        p.main_root = main;
    }
    Ok(p)
}

/// The main root from `git rev-parse --git-common-dir`, or `None` when git is missing or this is no repository.
fn git_main_root(dir: &Path, env: &dyn Fn(&mut Command)) -> Option<PathBuf> {
    let out = git_cmd(dir, env)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let common = text.lines().next()?.trim();
    if common.is_empty() {
        return None;
    }
    let common = Path::new(common);
    let common = if common.is_absolute() {
        clean(common)
    } else {
        clean(&dir.join(common))
    };
    Some(main_of_common(&common))
}

/// The main checkout of a common git dir: the parent of `<main>/.git`. A bare common dir has no checkout and
/// stands for itself, so a `caster.toml` is never found there and a known project reads as invalid.
fn main_of_common(common: &Path) -> PathBuf {
    match common.parent() {
        Some(parent) if common.file_name().is_some_and(|n| n == ".git") => parent.to_path_buf(),
        _ => common.to_path_buf(),
    }
}

fn git_cmd(dir: &Path, env: &dyn Fn(&mut Command)) -> Command {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args(["-c", "core.quotePath=false"])
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes when a GUI or hook process spawns git.
        c.creation_flags(0x0800_0000);
    }
    env(&mut c);
    c
}

/// Where a worktree's git data lives, read from the filesystem only.
#[derive(Debug, Clone, PartialEq)]
struct GitLayout {
    /// The directory holding `.git`.
    worktree: PathBuf,
    /// The git common dir (`<main>/.git` for a linked worktree).
    common_dir: PathBuf,
    main_root: PathBuf,
    /// A linked worktree: a `.git` file whose gitdir has a `commondir`.
    linked: bool,
}

/// The git layout of the worktree holding `start`, without spawning git. `Ok(None)`: no `.git` up the tree.
/// `Err`: a `.git` that does not resolve (a broken `gitdir` pointer), with the worktree root.
fn git_layout(start: &Path) -> Result<Option<GitLayout>, (PathBuf, String)> {
    let Some(worktree) = start.ancestors().find(|d| d.join(".git").exists()) else {
        return Ok(None);
    };
    let worktree = worktree.to_path_buf();
    let dotgit = worktree.join(".git");
    let fail = |why: String| Err((worktree.clone(), why));
    let git_dir = if dotgit.is_dir() {
        dotgit
    } else {
        let text = match std::fs::read_to_string(&dotgit) {
            Ok(t) => t,
            Err(e) => return fail(format!("cannot read the .git file: {}", e.kind())),
        };
        let Some(target) = text.lines().next().and_then(|l| l.trim().strip_prefix("gitdir:")) else {
            return fail("the .git file has no gitdir line".into());
        };
        let target = Path::new(target.trim());
        let dir = if target.is_absolute() {
            clean(target)
        } else {
            clean(&worktree.join(target))
        };
        if !dir.is_dir() {
            return fail(format!("the gitdir {} does not exist", dir.display()));
        }
        dir
    };
    let common_dir = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(t) => {
            let rel = Path::new(t.lines().next().unwrap_or("").trim());
            if rel.as_os_str().is_empty() {
                return fail("the commondir file is empty".into());
            }
            let dir = if rel.is_absolute() {
                clean(rel)
            } else {
                clean(&git_dir.join(rel))
            };
            if !dir.is_dir() {
                return fail(format!("the commondir {} does not exist", dir.display()));
            }
            dir
        }
        // No commondir: this checkout is its repository's main one (or a submodule, or a separate git dir).
        Err(_) => {
            return Ok(Some(GitLayout {
                main_root: worktree.clone(),
                common_dir: git_dir,
                worktree,
                linked: false,
            }));
        }
    };
    let main_root = main_of_common(&common_dir);
    Ok(Some(GitLayout {
        worktree,
        common_dir,
        main_root,
        linked: true,
    }))
}

fn listed(user: Option<&UserConfig>, dir: &Path) -> bool {
    let Some(u) = user else {
        return false;
    };
    let home = dirs::home_dir();
    u.projects.values().any(|p| {
        let repo = p.repo.trim();
        !repo.is_empty()
            && caster_op::expand_home(repo, home.as_deref())
                .or_else(|| Some(PathBuf::from(repo)))
                .is_some_and(|r| same_path(&r, dir))
    })
}

fn trusted(cwd: &Path, user: Option<&UserConfig>) -> Trusted {
    let start = absolute(cwd);
    let inner = git_layout(&start);
    let inner_worktree = match &inner {
        Ok(Some(l)) => Some(l.worktree.clone()),
        Err((w, _)) => Some(w.clone()),
        Ok(None) => None,
    };
    // A repository inside a linked worktree of a known project is that lane's own making (`git init`, a `.git`
    // file pointing anywhere): the enclosing project's trusted config applies, never the nested copy.
    if let Some(outer) = inner_worktree.and_then(|w| enclosing_linked(&w, user)) {
        return trusted_of(&outer);
    }
    match inner {
        Ok(Some(l)) if is_known(&l, user) => trusted_of(&l),
        Ok(Some(_)) => Trusted::NotAProject,
        Ok(None) => trusted_without_git(&start, user),
        Err((worktree, why)) if worktree.join(PROJECT_FILE).is_file() || listed(user, &worktree) => {
            Trusted::KnownInvalid {
                main_root: worktree,
                error: config_invalid(format!("cannot find the main checkout: {why}")),
            }
        }
        Err(_) => Trusted::NotAProject,
    }
}

/// A known project: a `caster.toml` at the main root or the worktree root, the marker under the common dir, or a
/// listing in the user config.
fn is_known(l: &GitLayout, user: Option<&UserConfig>) -> bool {
    l.main_root.join(PROJECT_FILE).exists()
        || l.worktree.join(PROJECT_FILE).is_file()
        || l.common_dir.join(COMMON_MARKER_DIR).is_dir()
        || listed(user, &l.main_root)
}

/// The outermost linked worktree of a known project strictly above `inner`, if any.
fn enclosing_linked(inner: &Path, user: Option<&UserConfig>) -> Option<GitLayout> {
    let mut found = None;
    let mut probe = inner.parent().map(Path::to_path_buf);
    while let Some(dir) = probe {
        probe = match git_layout(&dir) {
            Ok(Some(outer)) => {
                let next = outer.worktree.parent().map(Path::to_path_buf);
                if outer.linked && is_known(&outer, user) {
                    found = Some(outer);
                }
                next
            }
            Err((w, _)) => w.parent().map(Path::to_path_buf),
            Ok(None) => None,
        };
    }
    found
}

/// The trusted config of a known project's layout.
fn trusted_of(l: &GitLayout) -> Trusted {
    match load_trusted(&l.main_root) {
        Ok(p) => Trusted::Project(p),
        Err(error) => Trusted::KnownInvalid {
            main_root: l.main_root.clone(),
            error,
        },
    }
}

/// Outside git there are no worktrees: the nearest `caster.toml` is the only copy.
fn trusted_without_git(start: &Path, user: Option<&UserConfig>) -> Trusted {
    match find_project_file(start) {
        Some(file) => match Project::load(&file) {
            Ok(p) => Trusted::Project(p),
            Err(error) => Trusted::KnownInvalid {
                main_root: file.parent().map(Path::to_path_buf).unwrap_or_default(),
                error,
            },
        },
        None => match start.ancestors().find(|d| listed(user, d)) {
            Some(d) => Trusted::KnownInvalid {
                main_root: d.to_path_buf(),
                error: CasterError::new(
                    ErrorCode::ConfigMissing,
                    format!("no {PROJECT_FILE} in {}", d.display()),
                ),
            },
            None => Trusted::NotAProject,
        },
    }
}

/// The main root's config, or the integration worktree's when `git.integration_worktree` is set.
fn load_trusted(main: &Path) -> Result<Project, CasterError> {
    let mut p = Project::load(&main.join(PROJECT_FILE))?;
    p.main_root = main.to_path_buf();
    let iw = p.cfg.git.integration_worktree.trim();
    if iw.is_empty() {
        return Ok(p);
    }
    let dir = if Path::new(iw).is_absolute() {
        clean(Path::new(iw))
    } else {
        clean(&main.join(iw))
    };
    if same_path(&dir, main) {
        return Ok(p);
    }
    let mut q = Project::load(&dir.join(PROJECT_FILE)).map_err(|mut e| {
        e.message = format!("the integration worktree's config: {}", e.message);
        e
    })?;
    q.main_root = main.to_path_buf();
    Ok(q)
}

pub(crate) fn load_from_git_with(
    main_root: &Path,
    rev: &str,
    env: &dyn Fn(&mut Command),
) -> Result<Project, CasterError> {
    let rev = rev.trim();
    if rev.is_empty() || rev.starts_with('-') || rev.contains(['\n', '\0']) {
        return Err(CasterError::new(ErrorCode::Usage, format!("{rev:?} is not a revision")));
    }
    let git_failed = |what: &str| {
        CasterError::new(
            ErrorCode::GitFailed,
            format!("git {what} failed in {}", main_root.display()),
        )
    };
    let out = git_cmd(main_root, env)
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ])
        .output()
        .map_err(|_| git_failed("rev-parse"))?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || sha.is_empty() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("revision {rev:?} does not name a commit"),
        ));
    }
    let out = git_cmd(main_root, env)
        .args(["cat-file", "blob", &format!("{sha}:{PROJECT_FILE}")])
        .output()
        .map_err(|_| git_failed("cat-file"))?;
    if !out.status.success() {
        return Err(CasterError::new(
            ErrorCode::ConfigMissing,
            format!("{PROJECT_FILE} is not in {rev} ({})", &sha[..sha.len().min(7)]),
        ));
    }
    let text =
        String::from_utf8(out.stdout).map_err(|_| config_invalid(format!("{rev}:{PROJECT_FILE}: not UTF-8 text")))?;
    let main = absolute(main_root);
    let cfg = parse_project(&text, &format!("{rev}:{PROJECT_FILE}"), &main)?;
    Ok(Project {
        cfg,
        root: main.clone(),
        main_root: main,
        file: PathBuf::from(format!("{sha}:{PROJECT_FILE}")),
    })
}

/// The commit of a `<sha>:caster.toml` object name.
fn git_object_sha(file: &Path) -> Option<String> {
    if file.is_absolute() {
        return None;
    }
    let s = file.to_str()?;
    let sha = s.strip_suffix(&format!(":{PROJECT_FILE}"))?;
    (matches!(sha.len(), 40 | 64) && sha.chars().all(|c| c.is_ascii_hexdigit())).then(|| sha.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// Presets.

/// A gate and lane-setup preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    Rust,
    Node,
    Python,
    Go,
    Dotnet,
    Generic,
}

/// The preset a repository looks like, by the files at its root: `Cargo.toml`, `go.mod`, a `.sln`, `.csproj` or
/// `.fsproj`, `package.json`, then `pyproject.toml`, `setup.py`, `setup.cfg`, `requirements.txt` or `Pipfile`.
pub fn detect_preset(root: &Path) -> Preset {
    let has = |name: &str| root.join(name).is_file();
    if has("Cargo.toml") {
        return Preset::Rust;
    }
    if has("go.mod") {
        return Preset::Go;
    }
    let dotnet = std::fs::read_dir(root).ok().is_some_and(|rd| {
        rd.filter_map(Result::ok).any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy().to_ascii_lowercase();
            [".sln", ".slnx", ".csproj", ".fsproj"]
                .iter()
                .any(|ext| name.ends_with(ext))
        })
    });
    if dotnet {
        return Preset::Dotnet;
    }
    if has("package.json") {
        return Preset::Node;
    }
    if ["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "Pipfile"]
        .iter()
        .any(|f| has(f))
    {
        return Preset::Python;
    }
    Preset::Generic
}

/// The defaults of a preset for project `id`: the generic defaults of architecture §4.1 with the preset's gate
/// commands and lane setup. The generic preset leaves `gate.verify` empty, for `init` to ask.
pub fn preset(p: Preset, id: &str) -> ProjectConfig {
    let mut c = ProjectConfig::default();
    c.project.id = id.to_string();
    c.project.name = id.to_string();
    let (verify, fast, setup): (&str, &str, &[&str]) = match p {
        Preset::Rust => ("cargo test --workspace", "cargo fmt --check", &[]),
        Preset::Node => ("npm test", "", &["npm ci"]),
        Preset::Python => ("python -m pytest", "", &[]),
        Preset::Go => ("go test ./...", "go vet ./...", &[]),
        Preset::Dotnet => ("dotnet test", "dotnet format --verify-no-changes", &[]),
        Preset::Generic => ("", "", &[]),
    };
    c.gate.verify = caster_contracts::config::GateVerify::Command(verify.to_string());
    c.gate.fast = fast.to_string();
    c.lane.setup = setup.iter().map(|s| (*s).to_string()).collect();
    c
}

// ---------------------------------------------------------------------------------------------------------------
// The key table.

/// The shape of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A table of fixed keys.
    Section,
    /// A table of entries keyed by a name (`<name>` in the pattern).
    Map,
    /// An array of tables (`[]` in the pattern).
    List,
    /// A value.
    Leaf,
}

struct Row {
    key: &'static str,
    file: ConfigFile,
    kind: Kind,
    doc: &'static str,
}

const fn p(key: &'static str, kind: Kind, doc: &'static str) -> Row {
    Row {
        key,
        file: ConfigFile::Project,
        kind,
        doc,
    }
}

const fn u(key: &'static str, kind: Kind, doc: &'static str) -> Row {
    Row {
        key,
        file: ConfigFile::User,
        kind,
        doc,
    }
}

use Kind::{Leaf, List, Map, Section};

/// Every key of both files (architecture §4.1 and §4.2). `<x>` stands for any name, `[]` for any array element.
static ROWS: &[Row] = &[
    p(
        "schema",
        Leaf,
        "The config schema version: 1, or 2 once [specialists] or [proof] is set (schema 1 then fails with CFG003); a newer one fails with CONFIG_SCHEMA_NEWER.",
    ),
    p(
        "project",
        Section,
        "The project: its ID, name, owner language and milestone.",
    ),
    p(
        "project.id",
        Leaf,
        "Key into the ops dir and the user config. Required; init sets it to the repository directory's slug.",
    ),
    p("project.name", Leaf, "The project's display name."),
    p(
        "project.owner_language",
        Leaf,
        "The locale preset: en, pt-BR, or custom with a [questions] table. It sets the question markers and the owner's go and hold words.",
    ),
    p(
        "project.milestone",
        Leaf,
        "The milestone the project works toward, shown in status.",
    ),
    p(
        "git",
        Section,
        "Git facts: the remote, the integration branch, protected branches, hooks and lane branches.",
    ),
    p("git.remote", Leaf, "The only remote caster pushes to."),
    p(
        "git.remote_url",
        Leaf,
        "An optional regex the remote's URL must match before a push.",
    ),
    p(
        "git.require_private",
        Leaf,
        "How push knows the origin is private: \"verify\" (forge CLI, cached 24 h), \"attest\" (an owner act for the exact URL) or false.",
    ),
    p("git.integration_branch", Leaf, "The branch slices merge into."),
    p(
        "git.integration_worktree",
        Leaf,
        "The worktree that holds the integration branch; \"\" means the main checkout. When set, enforcement reads its caster.toml.",
    ),
    p("git.protected", Leaf, "Branch globs no lane commits to directly."),
    p("git.push_refs", Leaf, "The branches `caster push` may push."),
    p(
        "git.hooks_path",
        Leaf,
        "The git hooks directory caster installs (core.hooksPath).",
    ),
    p(
        "git.hooks_chain",
        Leaf,
        "Hook directories of a previous hook manager, found by init and run after caster's hooks.",
    ),
    p(
        "git.lane_branch_globs",
        List,
        "Branch globs that recognise lane branches, each with its kind (agent or workflow).",
    ),
    p("git.lane_branch_globs[].glob", Leaf, "A branch glob."),
    p(
        "git.lane_branch_globs[].kind",
        Leaf,
        "The lane kind of the branches it matches: agent or workflow.",
    ),
    p("guard", Section, "Paths agents may not change."),
    p(
        "guard.protected_paths",
        Leaf,
        "Path globs no lane or fixer may change; a lane commit touching one is refused at merge (PROTECTED_PATH_TOUCHED) unless the owner allows it. {paths.<key>} expands to that path.",
    ),
    p(
        "ids",
        Section,
        "The structural slice ID grammar; one description compiles to both a Rust regex and the POSIX ERE git needs.",
    ),
    p(
        "ids.track",
        Leaf,
        "The track pattern, in the subset: literals, [...] classes with ranges, ( | ) groups and ? * + {m} {m,n}. No \\d, \\w, (?, anchors or backreferences.",
    ),
    p("ids.step", Leaf, "The step pattern, in the same subset as ids.track."),
    p(
        "ids.separator",
        Leaf,
        "The text between track and step. Must not be empty.",
    ),
    p(
        "ids.step_required",
        Leaf,
        "Whether every ID has a step; false also accepts track-only IDs such as D1.",
    ),
    p(
        "ids.review_key",
        Leaf,
        "The file key of a slice's review: {id}, {track} and {step}, each with an optional |lower or |upper.",
    ),
    p(
        "ids.legacy_studies",
        Leaf,
        "Read study commits (\"slices W3-W11\") as planned slices.",
    ),
    p(
        "commits",
        Section,
        "Commit subject templates; trailers are what machines read.",
    ),
    p(
        "commits.brief",
        Leaf,
        "The subject of a brief commit. Placeholders: {ids}, {summary}.",
    ),
    p(
        "commits.lane",
        Leaf,
        "The subject of a lane commit. Placeholders: {id}, {summary}.",
    ),
    p(
        "commits.merge",
        Leaf,
        "The subject of a merge commit. Placeholders: {id}, {executor}, {sha7}, {summary}.",
    ),
    p(
        "commits.plan",
        Leaf,
        "The subject of a plan commit. Placeholders: {track}, {summary}.",
    ),
    p(
        "commits.owner",
        Leaf,
        "The subject of an owner commit. Placeholders: {date}, {summary}.",
    ),
    p(
        "commits.legacy_direct",
        Leaf,
        "A bare `<ID>: ...` commit on the integration branch counts as merged.",
    ),
    p(
        "paths",
        Section,
        "Where the process files live, relative to the repository; an @ops/ prefix means the durable ops dir.",
    ),
    p("paths.briefs", Leaf, "The briefs directory (<ID>.md)."),
    p("paths.plan", Leaf, "The planned slices (TOML)."),
    p("paths.status", Leaf, "STATUS.md: one line per merge."),
    p(
        "paths.decisions",
        Leaf,
        "DECISIONS.md: the append-only owner decisions.",
    ),
    p("paths.reviews", Leaf, "The rendered reviews, committed at merge."),
    p("paths.methodology", Leaf, "The project's adaptation of the method."),
    p("paths.pipeline_log", Leaf, "Measurements: finding, number, lesson."),
    p("paths.questions", Leaf, "The owner's questions file."),
    p("paths.scratch", Leaf, "A lane's scratch directory; must contain {id}."),
    p("gate", Section, "The verification gate every commit passes."),
    p(
        "gate.verify",
        Leaf,
        "The verify command (run by sh), or a list of steps. Required; the preset suggests one.",
    ),
    p(
        "gate.fast",
        Leaf,
        "The command for commits that touch only gate.fast_paths; \"\" disables the fast path. Defaults to the preset's.",
    ),
    p(
        "gate.fast_paths",
        Leaf,
        "Globs of paths whose commits take the fast gate.",
    ),
    p("gate.timeout_min", Leaf, "Minutes before a gate run is stopped."),
    p(
        "gate.detach_after_min",
        Leaf,
        "Above this median gate duration, lanes run `gate run --detach` and `gate wait`.",
    ),
    p("lane", Section, "How lanes start and report."),
    p(
        "lane.setup",
        Leaf,
        "Commands run in a fresh worktree, timed per step. Defaults to the preset's.",
    ),
    p(
        "lane.link_dirs",
        Leaf,
        "Immutable, content-addressed cache directories, hard-linked file by file into a new worktree.",
    ),
    p(
        "lane.copy_dirs",
        Leaf,
        "Cache directories written in place, copied into a new worktree (reflink when possible).",
    ),
    p(
        "lane.report_max_lines",
        Leaf,
        "The most lines a lane's final report may have.",
    ),
    p(
        "lane.stall_min",
        Leaf,
        "Minutes of transcript silence before a building lane is flagged stalled.",
    ),
    p("lane.max_parallel", Leaf, "The most lanes running at once."),
    p("brief", Section, "The brief lint."),
    p(
        "brief.max_words",
        Leaf,
        "The most prose words a brief may have (fenced blocks excluded).",
    ),
    p("brief.sections", Leaf, "The sections a brief must have, in order."),
    p(
        "brief.require_entry_point_test",
        Leaf,
        "Whether the acceptance block must name a test through the real entry point.",
    ),
    p("review", Section, "Blind reviews."),
    p("review.lenses", Leaf, "The lenses a reviewer scores."),
    p("review.scale", Leaf, "The top of each lens's score."),
    p("review.max_findings", Leaf, "The most findings a review may report."),
    p(
        "review.commit_rendered",
        Leaf,
        "Whether the rendered review is committed at merge.",
    ),
    p(
        "review.test_commands",
        Leaf,
        "Commands reviewers may run besides gate.verify and gate.fast.",
    ),
    p("merge", Section, "The merge step."),
    p(
        "merge.regen",
        Leaf,
        "A regeneration command run twice at merge; the second run must leave no diff.",
    ),
    p(
        "merge.rerun_acceptance",
        Leaf,
        "Whether merge finish re-runs the brief's acceptance.",
    ),
    p("roles", Section, "The model (and effort) of each role."),
    p(
        "roles.<role>",
        Section,
        "One role's model: model, effort and, for the merger, escalate.",
    ),
    p("roles.<role>.model", Leaf, "The model the role runs on."),
    p(
        "roles.<role>.effort",
        Leaf,
        "The role's effort: low, medium, high, xhigh or max.",
    ),
    p(
        "roles.<role>.escalate",
        Leaf,
        "The model the role escalates to (the merger, on conflict).",
    ),
    p(
        "roles.<role>.max_turns",
        Leaf,
        "The most turns of one headless engine step of the role (`--max-turns`); at least 1.",
    ),
    p(
        "roles.<role>.timeout_min",
        Leaf,
        "Minutes one headless engine step of the role may run before it is killed; at least 1.",
    ),
    p(
        "owner",
        Section,
        "The owner's words, what a hold blocks, and how requests to specialists wait.",
    ),
    p("owner.go_words", Leaf, "Words that lift a hold, added to the locale's."),
    p(
        "owner.hold_words",
        Leaf,
        "Words that start a hold, added to the locale's.",
    ),
    p("owner.hold_blocks", Leaf, "The roles a hold blocks from starting."),
    p(
        "owner.request_grace_s",
        Leaf,
        "Seconds a request to the specialists waits before intake, so a misfire costs one cancel.",
    ),
    p(
        "owner.quote_hold_over",
        Leaf,
        "A request's quote of more tasks than this waits for the owner's go.",
    ),
    p(
        "owner.vocative",
        Leaf,
        "Whether the owner may ask a specialist by name in their own Claude Code session (`<Name>, <text>`, `cancela R12`); off until a blocked prompt is confirmed to stay from the model and the entrypoint to be `cli` on the machine; the terminal and the app work regardless.",
    ),
    p(
        "owner.away_after_days",
        Leaf,
        "Days without an owner act after which the owner counts as away.",
    ),
    p(
        "owner_gates",
        List,
        "Gates the owner signs off, each covering slice ID globs. None by default.",
    ),
    p(
        "owner_gates[].name",
        Leaf,
        "The gate's name, as `signoff <name>` names it.",
    ),
    p("owner_gates[].covers", Leaf, "The slice ID globs the gate covers."),
    p("orchestrator", Section, "The orchestrator's context guard."),
    p(
        "orchestrator.context_guard",
        Leaf,
        "What a large read by the orchestrator does: deny, warn or off.",
    ),
    p(
        "orchestrator.max_read_lines",
        Leaf,
        "The longest file the orchestrator may read without a limit.",
    ),
    p(
        "orchestrator.snapshot_max_age_min",
        Leaf,
        "An older snapshot.json is recomputed before a launch check.",
    ),
    p(
        "engine",
        Section,
        "The engine: how many agents it runs, where it makes lanes, and what its agents get.",
    ),
    p(
        "engine.max_agents",
        Leaf,
        "The most agent steps (headless Claude sessions) the engine runs at once.",
    ),
    p(
        "engine.worktrees",
        Leaf,
        "Where the engine makes lane worktrees, relative to the main checkout; {project} is the project ID.",
    ),
    p(
        "engine.claude_auth",
        Leaf,
        "How agent steps sign in: subscription (no ANTHROPIC_API_KEY or ANTHROPIC_AUTH_TOKEN) or inherit.",
    ),
    p(
        "engine.cargo_jobs",
        Leaf,
        "CARGO_BUILD_JOBS of every agent step: the cargo jobs one step runs at once.",
    ),
    p("policy", Section, "Project rules added to the built-in policy."),
    p(
        "policy.deny_bash",
        List,
        "Project-specific Bash rules (R-PROJ-*). None by default.",
    ),
    p(
        "policy.deny_bash[].pattern",
        Leaf,
        "A regex over the command that the rule denies.",
    ),
    p(
        "policy.deny_bash[].unless",
        Leaf,
        "A regex that, when it also matches, lets the command pass.",
    ),
    p(
        "policy.deny_bash[].reason",
        Leaf,
        "Why the rule exists, shown with the denial.",
    ),
    p("policy.secret_paths", Leaf, "Extra path globs no agent may read."),
    p(
        "specialists",
        Map,
        "The project's specialists, by ID; none by default. Needs schema = 2. Each one's specialists/<id>/canon/** and specialists/<id>/proof/** are always protected.",
    ),
    p("specialists.<id>", Section, "One specialist of the project's team."),
    p(
        "specialists.<id>.name",
        Leaf,
        "The display name the owner calls the specialist by.",
    ),
    p(
        "specialists.<id>.scope",
        Leaf,
        "What the specialist covers, in one sentence.",
    ),
    p(
        "specialists.<id>.slices",
        Leaf,
        "The slice ID globs of the specialist's tracks.",
    ),
    p(
        "specialists.<id>.charter",
        Leaf,
        "The specialist's charter slice, <TRACK>0.",
    ),
    p(
        "specialists.<id>.owns",
        Leaf,
        "The path globs the specialist owns; none for a review-only specialist.",
    ),
    p(
        "specialists.<id>.lenses",
        Leaf,
        "The lenses the reviews of the specialist's slices score.",
    ),
    p(
        "specialists.<id>.produces",
        List,
        "The files the specialist produces for other specialists.",
    ),
    p("specialists.<id>.produces[].path", Leaf, "A path glob it produces."),
    p(
        "specialists.<id>.produces[].to",
        Leaf,
        "The specialists the path is for, by ID.",
    ),
    p(
        "specialists.<id>.classes",
        Map,
        "The specialist's classes of deliverable, by name.",
    ),
    p(
        "specialists.<id>.classes.<class>",
        Section,
        "One class of deliverable: taste, sample and paths.",
    ),
    p(
        "specialists.<id>.classes.<class>.taste",
        Leaf,
        "Whether every deliverable of the class reaches the owner (quality only the owner can judge).",
    ),
    p(
        "specialists.<id>.classes.<class>.sample",
        Leaf,
        "For a verifiable class, the share of deliverables the owner spot-checks, from 0.05 to 1.",
    ),
    p(
        "specialists.<id>.classes.<class>.paths",
        Leaf,
        "The path globs of the class's deliverables, inside the specialist's owns.",
    ),
    p(
        "specialists.<id>.models",
        Map,
        "A model per engine role for the specialist's steps, over [roles.<role>].",
    ),
    p(
        "specialists.<id>.models.<role>",
        Leaf,
        "The model the specialist's steps of the role run on; defaults to the role's model.",
    ),
    p(
        "specialists.<id>.max_parallel",
        Leaf,
        "The most of the specialist's lanes running at once; at least 1.",
    ),
    p(
        "specialists.<id>.paused",
        Leaf,
        "A retired specialist: it starts nothing, and its items keep guarding.",
    ),
    p(
        "proof",
        Section,
        "The project's instruments and proof jobs. Needs schema = 2 once a value differs from its default.",
    ),
    p(
        "proof.instrument_paths",
        Leaf,
        "Path globs of the programs that judge deliverables; always protected, whatever guard.protected_paths says.",
    ),
    p(
        "proof.night",
        Leaf,
        "The night window quiet items run in, HH:MM-HH:MM local time; \"\" runs none.",
    ),
    p(
        "proof.keep_caches",
        Leaf,
        "Cache directories a proof tree keeps between jobs.",
    ),
    p(
        "proof.unmeasured",
        Leaf,
        "Path globs a proof tree's sparse checkout leaves out.",
    ),
    p(
        "proof.env",
        Leaf,
        "KEY=VALUE variables added to a proof job's cleared environment.",
    ),
    p(
        "proof.fingerprint",
        Leaf,
        "Commands whose output every proof receipt records.",
    ),
    p(
        "proof.evidence_cap_mb",
        Leaf,
        "The largest evidence one item may leave, in MB; at least 1.",
    ),
    p(
        "proof.evidence_keep_days",
        Leaf,
        "The days a merged slice's evidence is kept.",
    ),
    p(
        "proof.max_jobs",
        Leaf,
        "The most proof jobs running at once; at least 1.",
    ),
    p(
        "questions",
        Section,
        "Question markers for owner_language = \"custom\"; unset keys keep the en marker.",
    ),
    p("questions.question", Leaf, "The marker of a question's text."),
    p("questions.context", Leaf, "The marker of a question's context."),
    p("questions.options", Leaf, "The marker of a question's options."),
    p("questions.default", Leaf, "The marker of a question's default."),
    p("questions.blocks", Leaf, "The marker of what a question blocks."),
    p("questions.source", Leaf, "The marker of a question's source."),
    p("questions.answer", Leaf, "The marker of the owner's answer."),
    u(
        "schema",
        Leaf,
        "The user config's schema version, 1; a newer one fails with CONFIG_SCHEMA_NEWER.",
    ),
    u("claude", Section, "Where Claude Code lives on this machine."),
    u(
        "claude.home",
        Leaf,
        "The Claude Code home; \"\" means $CLAUDE_CONFIG_DIR, else ~/.claude.",
    ),
    u("claude.cli", Leaf, "The Claude Code command."),
    u(
        "claude.plugin_dir",
        Leaf,
        "A plugin directory every engine step loads with --plugin-dir: an absolute path (~ expanded) outside the project's checkouts (main, integration and lane worktrees); \"\" means none, so steps use the plugins installed in Claude Code. Only the user config sets it.",
    ),
    u("ops", Section, "The durable ops dir."),
    u(
        "ops.root",
        Leaf,
        "The ops root; \"\" means <data_local_dir>/caster/ops. Each project's ops dir is <ops.root>/<project.id>/.",
    ),
    u(
        "projects",
        Map,
        "This machine's projects, by project ID, written by setup.",
    ),
    u(
        "projects.<id>",
        Section,
        "One project on this machine (machine facts only).",
    ),
    u(
        "projects.<id>.repo",
        Leaf,
        "The repository's path, so the app and doctor find it from anywhere.",
    ),
    u(
        "projects.<id>.orchestrator",
        Leaf,
        "The orchestrator session: auto, or a job name or short ID.",
    ),
    u("budget", Map, "Budget settings per provider."),
    u("budget.<provider>", Section, "One provider's budget settings."),
    u(
        "budget.<provider>.window",
        Leaf,
        "The quota window the budget verdict judges.",
    ),
    u(
        "budget.<provider>.window_share_of_week",
        Leaf,
        "The share of the week one full window takes; 0 means uncalibrated. `budget --calibrate` sets it once measured.",
    ),
    u("budget.<provider>.measured", Leaf, "The date of that measurement."),
    u(
        "cost_weights",
        Map,
        "cost_eq weights relative to input tokens, per model family; default applies to every family not listed.",
    ),
    u("cost_weights.<family>", Section, "One model family's cost_eq weights."),
    u("cost_weights.<family>.input", Leaf, "The weight of an input token."),
    u(
        "cost_weights.<family>.cache_write",
        Leaf,
        "The weight of a cache-write token.",
    ),
    u(
        "cost_weights.<family>.cache_read",
        Leaf,
        "The weight of a cache-read token.",
    ),
    u("cost_weights.<family>.output", Leaf, "The weight of an output token."),
    u("quota", Section, "Quota readings."),
    u("quota.claude", Leaf, "Whether caster reads the Claude quota."),
    u("quota.refresh_secs", Leaf, "Seconds between quota readings."),
];

/// A key split into segments, with `[n]` indices as `[]`.
fn segments(key: &str) -> Option<Vec<String>> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    key.split('.')
        .map(|s| {
            let s = s.trim();
            if s.is_empty() {
                return None;
            }
            Some(match s.find('[') {
                Some(i) if s.ends_with(']') => format!("{}[]", &s[..i]),
                _ => s.to_string(),
            })
        })
        .collect()
}

fn row_matches(row: &Row, segs: &[String]) -> bool {
    let pat: Vec<&str> = row.key.split('.').collect();
    pat.len() == segs.len()
        && pat.iter().zip(segs).all(|(p, k)| {
            if p.starts_with('<') {
                !k.is_empty() && !k.ends_with("[]")
            } else {
                *p == k
            }
        })
}

/// The row for `segs`, with its default; `None` when no row matches or a `<name>` does not resolve (an unknown
/// role).
fn find_row(segs: &[String], file: Option<ConfigFile>) -> Option<(&'static Row, Value)> {
    ROWS.iter()
        .filter(|r| file.is_none_or(|f| r.file == f))
        .filter(|r| row_matches(r, segs))
        .find_map(|r| default_for(r, segs).map(|d| (r, d)))
}

/// The default value of a row at `segs`. `None` when a `<name>` segment does not resolve.
fn default_for(row: &Row, segs: &[String]) -> Option<Value> {
    if let Some(v) = default_override(row) {
        return Some(v);
    }
    let mut cur = match row.file {
        ConfigFile::User => serde_json::to_value(UserConfig::default()).ok()?,
        _ => serde_json::to_value(ProjectConfig::default()).ok()?,
    };
    let pat: Vec<&str> = row.key.split('.').collect();
    for (i, (p, k)) in pat.iter().zip(segs).enumerate() {
        let prefix = pat[..=i].join(".");
        if p.ends_with("[]") {
            cur = element_default(row.file, &prefix, k)?;
        } else if p.starts_with('<') {
            cur = match cur.get(k.as_str()) {
                Some(v) => v.clone(),
                None => element_default(row.file, &prefix, k)?,
            };
        } else {
            cur = cur.get(*p).cloned().unwrap_or(Value::Null);
        }
    }
    Some(cur)
}

/// The default of one entry of a map or list; `name` is the entry's key. A specialist's `models.<role>` resolves
/// only for an engine role, to that role's model.
fn element_default(file: ConfigFile, pattern: &str, name: &str) -> Option<Value> {
    let v = match (file, pattern) {
        (ConfigFile::Project, "owner_gates[]") => serde_json::to_value(OwnerGate::default()),
        (ConfigFile::Project, "policy.deny_bash[]") => serde_json::to_value(DenyBashRule::default()),
        (ConfigFile::Project, "git.lane_branch_globs[]") => serde_json::to_value(LaneBranchGlob::default()),
        (ConfigFile::Project, "specialists.<id>") => serde_json::to_value(SpecialistSection::default()),
        (ConfigFile::Project, "specialists.<id>.produces[]") => serde_json::to_value(ProducedPath::default()),
        (ConfigFile::Project, "specialists.<id>.classes.<class>") => serde_json::to_value(SpecialistClass::default()),
        (ConfigFile::Project, "specialists.<id>.models.<role>") => {
            let roles = serde_json::to_value(RolesSection::default()).ok()?;
            return roles.get(name)?.get("model").cloned();
        }
        (ConfigFile::User, "projects.<id>") => serde_json::to_value(UserProject::default()),
        (ConfigFile::User, "budget.<provider>") => serde_json::to_value(BudgetCfg::default()),
        (ConfigFile::User, "cost_weights.<family>") => serde_json::to_value(CostWeights::default()),
        _ => return None,
    };
    v.ok()
}

/// Defaults that are not the serialised default: the `[questions]` markers fall back to `en`'s.
fn default_override(row: &Row) -> Option<Value> {
    if row.file != ConfigFile::Project {
        return None;
    }
    let en = crate::locale::preset("en");
    let v = match row.key {
        "questions" => json!({
            "question": en.question, "context": en.context, "options": en.options, "default": en.default,
            "blocks": en.blocks, "source": en.source, "answer": en.answer,
        }),
        "questions.question" => json!(en.question),
        "questions.context" => json!(en.context),
        "questions.options" => json!(en.options),
        "questions.default" => json!(en.default),
        "questions.blocks" => json!(en.blocks),
        "questions.source" => json!(en.source),
        "questions.answer" => json!(en.answer),
        _ => return None,
    };
    Some(v)
}

/// The owning file, default and documentation of a dotted key (`gate.verify`, `roles.lane.model`,
/// `projects.<id>.repo` as `projects.acme.repo`, `owner_gates[0].name`). Where both files have the key
/// (`schema`), the project file's is returned; [`explain_in`] chooses.
pub fn explain(key: &str) -> Option<KeyDoc> {
    explain_in(key, None)
}

/// [`explain`] in one file.
pub fn explain_in(key: &str, file: Option<ConfigFile>) -> Option<KeyDoc> {
    let segs = segments(key)?;
    let (row, default) = find_row(&segs, file)?;
    let mut d = KeyDoc::default();
    d.key = segs.join(".");
    d.file = row.file;
    d.default = default;
    d.doc = row.doc.to_string();
    Some(d)
}

/// Every key of both files, as its pattern (`projects.<id>.repo`), with its file, default and documentation.
pub fn all_keys() -> Vec<KeyDoc> {
    ROWS.iter()
        .map(|r| {
            let segs: Vec<String> = r.key.split('.').map(str::to_string).collect();
            let mut d = KeyDoc::default();
            d.key = r.key.to_string();
            d.file = r.file;
            d.default = default_for(r, &segs).unwrap_or(Value::Null);
            d.doc = r.doc.to_string();
            d
        })
        .collect()
}

#[cfg(test)]
mod tests;
