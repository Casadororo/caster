//! The launcher (docs/design/app.md §11): the project list, Create, Open folder, Remove from list and Delete, and
//! the switch between the launcher and one open project.
//!
//! The list is the user config's `[projects.*]`, read again at every call, plus the app's recent list
//! (`launcher.json`, §11.1), which keeps the unfinished setups. Rows carry opaque keys: the webview never passes a
//! path, and the only free text it sends is a [`ProjectName`]. A row's state is computed from the disk without
//! starting a process and without a project read: a listed project whose `caster.toml` is missing is "needs setup",
//! never a slot.

use crate::adopt::{self, CliCall};
use crate::ipc::types::{AppMode, LauncherRow, LauncherView, RowState};
use crate::paths::{AppPaths, plain, plain_text, shorten, write_atomic};
use crate::state::AppCore;
use caster_contracts::adopt::UninstallOutput;
use caster_contracts::config::UserConfig;
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The most recent projects the launcher keeps.
const RECENT_MAX: usize = 50;

/// A project name typed in the launcher (§11.2): 1 to 64 characters of `[A-Za-z0-9._-]`, not `.` or `..`, no trailing
/// dot, and not a Windows reserved device name (`CON`, `NUL`, `COM1` …, with or without an extension).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName(String);

impl ProjectName {
    pub const MAX: usize = 64;

    pub fn parse(text: &str) -> Result<Self, CasterError> {
        let shown: String = text.chars().take(Self::MAX).collect();
        let bad = |why: &str| CasterError::new(ErrorCode::Usage, format!("{shown:?} {why}"));
        if text.is_empty() {
            return Err(CasterError::new(ErrorCode::Usage, "the project needs a name"));
        }
        if text.chars().count() > Self::MAX {
            return Err(bad("is longer than 64 characters"));
        }
        if !text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(bad("may use only letters, digits, `.`, `_` and `-`"));
        }
        if text == "." || text == ".." {
            return Err(bad("is not a folder name"));
        }
        if text.ends_with('.') {
            return Err(bad("may not end with a dot"));
        }
        let stem = text.split('.').next().unwrap_or_default().to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit()
                && stem.as_bytes()[3] != b'0');
        if reserved {
            return Err(bad("is a name Windows reserves for a device"));
        }
        Ok(Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `launcher.json`: the last location of Create and the projects opened or set up from the app, newest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub last_location: Option<PathBuf>,
    pub projects: Vec<RecentEntry>,
}

/// One recent project: its folder, its name, when the app last opened it or started its setup, and whether the
/// app made the folder (Create), which Delete accepts as the project's own folder (§11.4).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentEntry {
    pub folder: PathBuf,
    pub name: String,
    pub opened: Option<DateTime<Utc>>,
    pub created: bool,
}

impl Recent {
    /// Puts `folder` first, named `name`, opened now; whether the app created it is kept.
    pub fn touch(&mut self, folder: &Path, name: &str) {
        let folder = plain(folder);
        let created = self.created(&folder);
        self.projects.retain(|e| !caster_op::same_path(&e.folder, &folder));
        self.projects.insert(
            0,
            RecentEntry {
                folder,
                name: name.to_string(),
                opened: Some(chrono::SubsecRound::trunc_subsecs(Utc::now(), 0)),
                created,
            },
        );
        self.projects.truncate(RECENT_MAX);
    }

    /// Records that the app made `folder` (Create), after [`Recent::touch`].
    pub fn mark_created(&mut self, folder: &Path) {
        if let Some(e) = self
            .projects
            .iter_mut()
            .find(|e| caster_op::same_path(&e.folder, folder))
        {
            e.created = true;
        }
    }

    /// Whether the app made `folder` through Create.
    pub fn created(&self, folder: &Path) -> bool {
        self.projects
            .iter()
            .any(|e| e.created && caster_op::same_path(&e.folder, folder))
    }

    /// Forgets `folder`.
    pub fn forget(&mut self, folder: &Path) {
        self.projects.retain(|e| !caster_op::same_path(&e.folder, folder));
    }

    fn opened(&self, folder: &Path) -> Option<DateTime<Utc>> {
        self.projects
            .iter()
            .find(|e| caster_op::same_path(&e.folder, folder))
            .and_then(|e| e.opened)
    }
}

/// The recent list; empty when the file is missing or unreadable.
pub fn load(paths: &AppPaths) -> Recent {
    std::fs::read(paths.launcher())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes the recent list.
pub fn save(paths: &AppPaths, r: &Recent) -> Result<(), CasterError> {
    let mut text = serde_json::to_string_pretty(r)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the recent list does not serialise"))?;
    text.push('\n');
    write_atomic(&paths.launcher(), text.as_bytes())
}

/// Changes the recent list on disk.
fn update(core: &AppCore, f: impl FnOnce(&mut Recent)) -> Result<(), CasterError> {
    let _one = core.settings_write_lock();
    let mut r = load(&core.paths);
    f(&mut r);
    save(&core.paths, &r)
}

/// Puts a folder first in the recent list (a failure to write it is logged, never fatal).
pub(crate) fn remember(core: &AppCore, folder: &Path, name: &str) {
    if let Err(e) = update(core, |r| r.touch(folder, name)) {
        core.log_error("launcher", &e);
    }
}

/// A folder's state as the launcher shows it, from the disk only: no process, no project read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub state: RowState,
    pub detail: String,
    /// The project's name from its `caster.toml`, when that loads.
    pub name: Option<String>,
}

/// The state of `folder` (§11.1). `listed`: the user config has a `[projects.*]` entry for it.
pub fn classify(folder: &Path, listed: bool) -> Classified {
    let c = |state, detail: &str, name| Classified {
        state,
        detail: detail.to_string(),
        name,
    };
    if !folder.is_dir() {
        return c(RowState::FolderMissing, "the folder is missing", None);
    }
    let file = folder.join("caster.toml");
    if !file.is_file() {
        let why = if listed {
            "listed on this machine, but it has no caster.toml: continue its setup"
        } else {
            "no caster.toml yet: set it up"
        };
        return c(RowState::NeedsSetup, why, None);
    }
    match caster_core::config::Project::load(&file) {
        Err(e) => {
            let line = plain_text(e.message.lines().next().unwrap_or_default());
            c(RowState::ConfigError, &adopt::redact(&line), None)
        }
        Ok(p) => {
            let name = Some(p.cfg.project.name.trim().to_string())
                .filter(|n| !n.is_empty())
                .or_else(|| Some(p.cfg.project.id.clone()).filter(|n| !n.is_empty()));
            if listed {
                c(RowState::Ready, "", name)
            } else {
                c(RowState::NeedsSetup, "not set up on this machine yet", name)
            }
        }
    }
}

/// One row with the folder it stands for, which stays in Rust.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub key: String,
    pub name: String,
    pub folder: PathBuf,
    pub state: RowState,
    pub detail: String,
    /// The `[projects.<id>]` key, when listed.
    pub id: Option<String>,
    opened: Option<DateTime<Utc>>,
}

/// The length of a row key: `p` and 16 hex digits.
pub const ROW_KEY_LEN: usize = 17;

/// The opaque key of a folder: a digest of its plain, lowercase path.
pub fn row_key(folder: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    plain(folder)
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
        .hash(&mut h);
    format!("p{:016x}", h.finish())
}

/// The user config as it is now on disk (`--user-config`, `CASTER_CONFIG`, then the default location).
pub(crate) fn fresh_user(core: &AppCore) -> Result<(UserConfig, Option<PathBuf>), CasterError> {
    let explicit = crate::projects::explicit_user_config(&core.launch, &core.env);
    caster_core::config::load_user(explicit.as_deref())
}

/// A `[projects.<id>]` repo as a plain absolute folder.
pub(crate) fn listed_folder(core: &AppCore, repo: &str) -> Option<PathBuf> {
    let raw = repo.trim();
    if raw.is_empty() {
        return None;
    }
    let home = core.env.home();
    Some(plain(
        &caster_op::expand_home(raw, home.as_deref()).unwrap_or_else(|| PathBuf::from(raw)),
    ))
}

/// The listed project whose folder is `folder` itself: its ID and its folder. A folder inside a listed project is
/// not that project (§11.2): it gets its own repository and setup, never the enclosing project's.
pub(crate) fn listed_for(core: &AppCore, user: &UserConfig, folder: &Path) -> Option<(String, PathBuf)> {
    user.projects.iter().find_map(|(id, p)| {
        let repo = listed_folder(core, &p.repo)?;
        caster_op::same_path(&repo, folder).then(|| (id.clone(), repo))
    })
}

/// The folder a launch's `-C <dir>` names (§11.6): the repository `dir` is in, as the CLI's `-C` finds it (`dir`
/// itself when it holds `.git`, else the nearest folder above it that does), or `dir` outside any repository.
pub fn launch_root(dir: &Path) -> PathBuf {
    let dir = plain(dir);
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map_or_else(|| dir.clone(), Path::to_path_buf)
}

/// Every row: the listed projects, then the recent ones that are not listed, newest first, then by name.
pub(crate) fn rows(core: &AppCore) -> (Vec<Row>, Option<CasterError>) {
    let (user, error) = match fresh_user(core) {
        Ok((u, _)) => (u, None),
        Err(e) => (UserConfig::default(), Some(adopt::redact_error(e))),
    };
    let recent = load(&core.paths);
    let mut out: Vec<Row> = Vec::new();
    for (id, p) in &user.projects {
        let Some(folder) = listed_folder(core, &p.repo) else {
            continue;
        };
        if out.iter().any(|r| caster_op::same_path(&r.folder, &folder)) {
            continue;
        }
        let c = classify(&folder, true);
        out.push(Row {
            key: row_key(&folder),
            name: c.name.clone().unwrap_or_else(|| id.clone()),
            opened: recent.opened(&folder),
            folder,
            state: c.state,
            detail: c.detail,
            id: Some(id.clone()),
        });
    }
    for e in &recent.projects {
        let folder = plain(&e.folder);
        if out.iter().any(|r| caster_op::same_path(&r.folder, &folder)) {
            continue;
        }
        let c = classify(&folder, false);
        out.push(Row {
            key: row_key(&folder),
            name: c.name.clone().unwrap_or_else(|| e.name.clone()),
            opened: e.opened,
            folder,
            state: c.state,
            detail: c.detail,
            id: None,
        });
    }
    out.sort_by(|a, b| {
        b.opened
            .cmp(&a.opened)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });
    (out, error)
}

/// The row a webview key names: `USAGE` for a key the list does not hold.
fn row(core: &AppCore, key: &str) -> Result<Row, CasterError> {
    rows(core).0.into_iter().find(|r| r.key == key).ok_or_else(|| {
        let shown: String = key.chars().take(24).collect();
        CasterError::new(ErrorCode::Usage, format!("no project {shown:?} in the list"))
    })
}

/// Why Create, Open, Remove and Delete are not offered: no CLI, or owner acts off. Empty when they are.
fn note(core: &AppCore) -> String {
    let owner = core.owner();
    if !core.cli_found() {
        return "No caster CLI beside the app or on PATH: install caster to create or open projects.".into();
    }
    if !owner.acts {
        return format!("Owner acts are off: {}.", owner.reasons.join("; "));
    }
    String::new()
}

/// `launcher_list` (§11.1).
pub fn launcher_view(core: &AppCore) -> LauncherView {
    let (rows, error) = rows(core);
    let home = core.env.home();
    let note = note(core);
    LauncherView {
        version: crate::version::APP_VERSION.to_string(),
        caster_cli: core.cli_version.clone(),
        acts: note.is_empty(),
        note,
        lang: core.settings().owner_language,
        projects: rows
            .into_iter()
            .map(|r| LauncherRow {
                shown: shorten(&r.folder, home.as_deref()),
                key: r.key,
                name: r.name,
                state: r.state,
                detail: r.detail,
                listed: r.id.is_some(),
            })
            .collect(),
        error,
    }
}

/// What the window shows now. A project named at launch that needs setup starts its setup flow here, on the first
/// call, so the CLI it needs runs on the blocking pool rather than at start.
pub fn app_mode(core: &AppCore) -> AppMode {
    if let Some(folder) = core.take_pending_setup() {
        match open_path(core, &folder) {
            Ok(m) => return m,
            Err(e) => core.set_launch_note(&adopt::redact(&plain_text(&e.message))),
        }
    }
    let m = core.mode();
    core.clear_launch_note();
    m
}

/// Opens a folder: a listed project whose config loads opens; a folder that needs setup starts its setup flow at
/// the step it is at (§11.2, "Open folder"); a config error or a missing folder refuses with the reason.
pub fn open_path(core: &AppCore, folder: &Path) -> Result<AppMode, CasterError> {
    let folder = plain(folder);
    let (user, _) = fresh_user(core)?;
    let listed = listed_for(core, &user, &folder);
    let folder = listed.as_ref().map_or(folder, |(_, repo)| repo.clone());
    let c = classify(&folder, listed.is_some());
    let shown = shorten(&folder, core.env.home().as_deref());
    match c.state {
        RowState::Ready => {
            let (id, _) = listed.ok_or_else(|| CasterError::new(ErrorCode::Internal, "a ready row is listed"))?;
            open_project(core, &user, &id, &folder)
        }
        RowState::ConfigError => Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("{shown}: caster.toml does not load: {}", c.detail),
        )),
        RowState::FolderMissing => Err(CasterError::new(ErrorCode::NotFound, format!("{shown} is missing"))),
        _ => {
            adopt::folder_check(core, &folder)?;
            let name = c.name.clone().unwrap_or_else(|| folder_name(&folder));
            remember(core, &folder, &name);
            // A second launch while a project is open switches the window to this setup flow (§11.6).
            if core.mode().mode == crate::ipc::types::ModeWord::Project {
                core.close_project();
            }
            adopt::begin(core, folder, None)?;
            Ok(core.mode())
        }
    }
}

/// Opens a listed project whose config loads: its slot becomes the app's only slot (§11.4).
pub(crate) fn open_project(core: &AppCore, user: &UserConfig, id: &str, folder: &Path) -> Result<AppMode, CasterError> {
    let orchestrator = user.projects.get(id).map_or("auto", |p| p.orchestrator.as_str());
    let slot = crate::projects::build_slot(id, folder, orchestrator, &core.launch, &core.env, &core.sessions);
    if slot.factory().is_none() {
        return Err(slot
            .error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load")));
    }
    let name = slot.name.clone();
    core.open_slot(slot);
    remember(core, folder, &name);
    Ok(core.mode())
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map_or_else(|| folder.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// `launcher_open`: a row's project, or its setup.
pub fn launcher_open(core: &AppCore, key: &str) -> Result<AppMode, CasterError> {
    let r = row(core, key)?;
    open_path(core, &r.folder)
}

/// Where the folder picker starts: the last location of Create when it still exists.
fn start_dir(core: &AppCore) -> Option<PathBuf> {
    load(&core.paths).last_location.filter(|d| d.is_dir())
}

/// Opens the native folder picker (one dialog at a time); the path stays in Rust, plain.
fn pick(core: &AppCore, start: Option<&Path>) -> Result<Option<PathBuf>, CasterError> {
    let confirm = core.confirm()?;
    let picked = {
        let _dialog = core.confirm_slot().take()?;
        confirm.choose_folder(start)
    };
    Ok(picked.map(|p| plain(&std::fs::canonicalize(&p).unwrap_or(p))))
}

/// `launcher_open_folder` (§11.2): the owner check, the picker, then [`open_path`].
pub fn launcher_open_folder(core: &AppCore) -> Result<AppMode, CasterError> {
    let start = start_dir(core);
    adopt::folder_check(core, start.as_deref().unwrap_or(&core.paths.root))?;
    let Some(folder) = pick(core, start.as_deref())? else {
        return Ok(core.mode());
    };
    adopt::folder_check(core, &folder)?;
    open_path(core, &folder)
}

/// `launcher_create` (§11.2): the name is checked first; then the picker for the location, one confirm, the folder
/// (which must not exist) and `git init`. The setup flow continues at Adopt.
pub fn launcher_create(core: &AppCore, name: &str) -> Result<AppMode, CasterError> {
    let name = ProjectName::parse(name)?;
    let start = start_dir(core);
    adopt::folder_check(core, start.as_deref().unwrap_or(&core.paths.root))?;
    let Some(location) = pick(core, start.as_deref())? else {
        return Ok(core.mode());
    };
    let folder = location.join(name.as_str());
    let shown_location = location.display().to_string();
    if folder.exists() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "{} exists already: choose another name, or Open folder as project",
                folder.display()
            ),
        ));
    }
    adopt::folder_check(core, &location)?;
    if !adopt::confirm_run(
        core,
        "Create project",
        format!(
            "Create {} in {shown_location}: creates the folder and runs git init in it. Nothing else is written until you apply the next step.",
            name.as_str()
        ),
        "Create",
    )? {
        return Ok(core.mode());
    }
    adopt::folder_check(core, &location)?;
    std::fs::create_dir(&folder).map_err(|e| {
        CasterError::new(
            ErrorCode::Io,
            format!("cannot create {}: {}", folder.display(), e.kind()),
        )
    })?;
    if let Err(e) = update(core, |r| {
        r.last_location = Some(location.clone());
        r.touch(&folder, name.as_str());
        r.mark_created(&folder);
    }) {
        core.log_error("launcher", &e);
    }
    let git = adopt::run(core, CliCall::GitInit, &folder);
    adopt::begin(core, folder, Some(git))?;
    Ok(core.mode())
}

/// `launcher_reveal`: Show in Explorer. It writes nothing and needs no owner act.
pub fn launcher_reveal(core: &AppCore, key: &str) -> Result<(), CasterError> {
    let r = row(core, key)?;
    core.shell()?.reveal(&r.folder)
}

/// `caster uninstall --scope machine` in `folder`: its plan, or its apply.
fn uninstall(core: &AppCore, folder: &Path, apply: bool) -> Result<UninstallOutput, CasterError> {
    let call = if apply {
        CliCall::UninstallMachine
    } else {
        CliCall::UninstallMachinePlan
    };
    let out = adopt::run(core, call, folder)?;
    if let Some(e) = out.error {
        return Err(adopt::redact_error(e));
    }
    serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.uninstall/1 data"))
}

/// The uninstall plan of a listed row, or why the CLI cannot remove it (with the terminal command).
fn uninstall_plan(core: &AppCore, r: &Row) -> Result<UninstallOutput, CasterError> {
    let id = r.id.clone().unwrap_or_default();
    let by_hand = |why: String| CasterError::new(ErrorCode::Usage, why).with_run("caster uninstall --scope machine");
    if !r.folder.is_dir() {
        return Err(by_hand(format!(
            "{} is missing, so `caster uninstall --scope machine` cannot run in it; remove [projects.{id}] from the user config in a terminal or an editor",
            r.folder.display()
        )));
    }
    let plan = uninstall(core, &r.folder, false)?;
    if plan.plan.steps.is_empty() {
        return Err(by_hand(format!(
            "`caster uninstall --scope machine` found nothing caster setup added for {id} on this machine; its [projects.{id}] entry was not written by setup, so remove it from the user config by hand"
        )));
    }
    Ok(plan)
}

/// The plan of an uninstall in one line.
fn removal_summary(plan: &UninstallOutput) -> String {
    let n = plan.plan.steps.len();
    format!(
        "caster uninstall --scope machine removes {n} entr{} that setup added (the user config's entry, the plugin installation; the shared marketplace stays while another project uses it)",
        if n == 1 { "y" } else { "ies" }
    )
}

/// `launcher_remove` (§11.4): a listed project goes through `caster uninstall --scope machine` (plan, native confirm,
/// apply); an unfinished setup leaves the recent list after a confirm. The project's files are untouched.
pub fn launcher_remove(core: &AppCore, key: &str) -> Result<LauncherView, CasterError> {
    let r = row(core, key)?;
    let check_dir = if r.folder.is_dir() {
        r.folder.clone()
    } else {
        core.paths.root.clone()
    };
    adopt::folder_check(core, &check_dir)?;
    if r.id.is_none() {
        if adopt::confirm_run(
            core,
            "Remove from list",
            format!(
                "Remove {} from the list. The app forgets it; the folder {} and its files are untouched.",
                r.name,
                r.folder.display()
            ),
            "Remove",
        )? {
            update(core, |x| x.forget(&r.folder))?;
        }
        return Ok(launcher_view(core));
    }
    let plan = uninstall_plan(core, &r)?;
    if !adopt::confirm_run(
        core,
        "Remove from list",
        format!(
            "Remove {} from this machine: runs `caster uninstall --scope machine` in {}. It {}. The project's files are untouched.",
            r.name,
            r.folder.display(),
            removal_summary(&plan).trim_start_matches("caster uninstall --scope machine ")
        ),
        "Remove",
    )? {
        return Ok(launcher_view(core));
    }
    adopt::folder_check(core, &r.folder)?;
    let done = uninstall(core, &r.folder, true)?;
    if !adopt::same_plan(&plan.plan, &done.plan) {
        core.log_error(
            "launcher",
            &CasterError::new(ErrorCode::Internal, "the uninstall applied differed from its plan"),
        );
    }
    update(core, |x| x.forget(&r.folder))?;
    Ok(launcher_view(core))
}

/// Why `folder` may not go to the Recycle Bin (§11.4), or `None`: a drive root, the home folder or one above it, a
/// folder that holds another project of the list, a folder that is not its project's root (inside another
/// repository or project), and a folder that is not a project's own: it holds no `.git` and no `caster.toml`, and
/// the app did not make it through Create (a `Documents` opened as a folder, say).
pub(crate) fn unsafe_to_delete(core: &AppCore, folder: &Path, rows: &[Row]) -> Option<String> {
    let folder = plain(folder);
    if folder.parent().is_none() {
        return Some(format!("{} is a drive root", folder.display()));
    }
    let homes = [core.env.home(), crate::paths::system_home()];
    for home in homes.iter().flatten().map(|h| plain(h)) {
        if caster_op::same_path(&home, &folder) || caster_op::is_within(&home, &folder) {
            return Some(format!("{} is the home folder or holds it", folder.display()));
        }
    }
    if let Some(other) = rows
        .iter()
        .find(|r| !caster_op::same_path(&r.folder, &folder) && caster_op::is_within(&r.folder, &folder))
    {
        return Some(format!(
            "{} holds another project of the list, {}",
            folder.display(),
            other.name
        ));
    }
    if let Some(outer) = folder
        .ancestors()
        .skip(1)
        .find(|d| d.join(".git").exists() || d.join("caster.toml").is_file())
    {
        return Some(format!(
            "{} is not a project's root: it is inside {}",
            folder.display(),
            outer.display()
        ));
    }
    let own =
        folder.join(".git").exists() || folder.join("caster.toml").is_file() || load(&core.paths).created(&folder);
    if !own {
        return Some(format!(
            "{} holds no .git and no caster.toml, and the app did not create it: it is not a project's own folder",
            folder.display()
        ));
    }
    None
}

/// `launcher_delete` (§11.4): Remove from list, then the folder goes to the Recycle Bin, after one native confirm
/// that names both. Unsafe folders are refused before any dialog.
pub fn launcher_delete(core: &AppCore, key: &str) -> Result<LauncherView, CasterError> {
    let all = rows(core).0;
    let r = all
        .iter()
        .find(|x| x.key == key)
        .cloned()
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "no such project in the list"))?;
    if !r.folder.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("{} is missing: use Remove from list", r.folder.display()),
        ));
    }
    if let Some(why) = unsafe_to_delete(core, &r.folder, &all) {
        return Err(CasterError::new(ErrorCode::Usage, format!("Delete refused: {why}")));
    }
    let shell = core.shell()?;
    adopt::folder_check(core, &r.folder)?;
    let plan = match &r.id {
        Some(_) => Some(uninstall_plan(core, &r)?),
        None => None,
    };
    let first = plan
        .as_ref()
        .map_or_else(String::new, |p| format!("First {}. ", removal_summary(p)));
    if !adopt::confirm_run(
        core,
        "Delete project",
        format!(
            "Delete {}: {first}Then the folder {} and everything in it go to the Recycle Bin, where you can restore them. Nothing is deleted permanently.",
            r.name,
            r.folder.display()
        ),
        "Move to Recycle Bin",
    )? {
        return Ok(launcher_view(core));
    }
    adopt::folder_check(core, &r.folder)?;
    if plan.is_some() {
        uninstall(core, &r.folder, true)?;
    }
    if core.open_folder().is_some_and(|f| caster_op::same_path(&f, &r.folder)) {
        core.close_project();
    }
    shell.recycle(&r.folder)?;
    update(core, |x| x.forget(&r.folder))?;
    Ok(launcher_view(core))
}

/// `project_close` (§11.4): back to the launcher. Nothing on disk changes.
pub fn project_close(core: &AppCore) -> AppMode {
    core.close_project();
    core.mode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names_are_checked() {
        for ok in [
            "acme",
            "acme-api",
            "a.b_c",
            "X1",
            &"a".repeat(64),
            "console",
            "com0",
            "lpt",
        ] {
            assert!(ProjectName::parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a.",
            "a b",
            "a/b",
            r"a\b",
            "ação",
            "CON",
            "con.txt",
            "nul",
            "COM1",
            "lpt9.log",
            &"a".repeat(65),
            "a:b",
            "\u{0}",
        ] {
            assert!(ProjectName::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn recent_list_keeps_the_newest_first() {
        let mut r = Recent::default();
        r.touch(Path::new(r"C:\a"), "a");
        r.touch(Path::new(r"C:\b"), "b");
        r.touch(Path::new(r"\\?\C:\a"), "a");
        assert_eq!(
            r.projects.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(r.projects[0].folder, PathBuf::from(r"C:\a"), "stored plain");
        r.forget(Path::new(r"C:\b"));
        assert_eq!(r.projects.len(), 1);
        assert_eq!(row_key(Path::new(r"\\?\C:\A\")), row_key(Path::new(r"c:\a")));
    }
}
