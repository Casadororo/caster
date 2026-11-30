//! PreToolUse (architecture §10.4): the policy of §11 for the resolved role, plus the checks only the hook can
//! make. Every entry point returns at once when it has nothing to say; none spawns git.
//!
//! | Tool | Check |
//! |---|---|
//! | `Bash`, `PowerShell` (and `Monitor` commands) | `check_bash` for the role; a lane's plain `git commit` is corrected to `caster lane commit`; `caster lane setup --id <ID>` completes the lane's record |
//! | `Edit`, `Write`, `MultiEdit`, `NotebookEdit` | `check_path` for a write |
//! | `Read`, `Grep`, `Glob` | `check_path` for a read; reviewers and digests may not search a tree that holds reviews, decisions or the ops dir; the orchestrator's `Read` of a long file without `limit` (R-CTX-01) |
//! | `Agent`, `Task`, `Workflow` | the launch checks of [`crate::launch`] |
//! | `SendMessage` | only to a recorded Agent lane or a known session (R-WF-01) |
//! | `mcp__plugin_caster_*__<tool>` | role gating by the registry's `McpMeta.roles` (§9); `ask_add` reaches an agent role only in an engine step's session (engine §7) |

use crate::Call;
use crate::files;
use crate::launch;
use crate::role;
use crate::util;
use caster_contracts::config::{ContextGuard, LaneKind};
use caster_contracts::hook::{HookEvent, HookOutput, PermissionDecision, PreToolUseOutput};
use caster_contracts::ledger::Role;
use caster_policy::git::{GitGlobal, parse as parse_git};
use caster_policy::lex::{self, Segment};
use caster_policy::{Access, BashContext, Shell, Verdict, check_bash_with, check_path};
use serde_json::Value;
use std::cell::Cell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

thread_local! {
    /// The time this thread spent inside the policy engine's checks since the last [`take_engine_time`].
    static ENGINE_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Runs one policy engine check and adds its duration to the thread's engine time.
fn engine<T>(check: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let v = check();
    let took = start.elapsed();
    ENGINE_TIME.with(|t| t.set(t.get().saturating_add(took)));
    v
}

/// The time this thread spent inside the policy engine's checks (`check_bash_with`, `check_path`) since the last
/// call, which resets it. The in-process benchmark subtracts it from each PreToolUse call to get the hook's own
/// share of that call (architecture §10.4).
pub fn take_engine_time() -> Duration {
    ENGINE_TIME.with(|t| t.replace(Duration::ZERO))
}

/// A PreToolUse answer before it becomes hook output: a decision with its reason, and facts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    pub decision: Option<(PermissionDecision, String)>,
    pub notes: Vec<String>,
}

impl Answer {
    pub fn pass() -> Self {
        Self::default()
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Some((PermissionDecision::Deny, reason.into())),
            notes: Vec::new(),
        }
    }

    pub fn ask(reason: impl Into<String>) -> Self {
        Self {
            decision: Some((PermissionDecision::Ask, reason.into())),
            notes: Vec::new(),
        }
    }

    pub fn is_pass(&self) -> bool {
        self.decision.is_none()
    }

    /// The answer as hook output. A pass carries no `permissionDecision` (an explicit allow would skip the user's
    /// own permission prompt); its facts go into `additionalContext`.
    pub fn into_output(self) -> HookOutput {
        let notes = (!self.notes.is_empty()).then(|| self.notes.join("\n"));
        match self.decision {
            None => match notes {
                Some(n) => HookOutput::context(HookEvent::PreToolUse, n),
                None => HookOutput::default(),
            },
            Some((d, reason)) => {
                let mut p = match d {
                    PermissionDecision::Ask => PreToolUseOutput::ask(reason),
                    _ => PreToolUseOutput::deny(reason),
                };
                p.additional_context = notes;
                p.into()
            }
        }
    }
}

/// `<RULE>: <reason>. Use: <command>`.
pub(crate) fn denial(rule: &str, reason: &str, hint: Option<&str>) -> String {
    let reason = reason.trim().trim_end_matches('.');
    match hint.map(str::trim).filter(|h| !h.is_empty()) {
        Some(h) => format!("{rule}: {reason}. Use: {h}"),
        None => format!("{rule}: {reason}."),
    }
}

/// A policy verdict as an answer.
pub(crate) fn from_verdict(v: Verdict) -> Answer {
    match v {
        Verdict::Deny { rule, reason, hint } => {
            let (rule, reason) = exact_rule(rule, &reason);
            Answer::deny(denial(&rule, &reason, hint.as_deref()))
        }
        Verdict::Ask { rule, reason } => {
            let (rule, reason) = exact_rule(rule, &reason);
            Answer::ask(denial(&rule, &reason, None))
        }
        _ => Answer::pass(),
    }
}

/// The exact rule of a verdict from a rule family: the engine reports a project rule as `R-PROJ-*` with its ID in
/// final parentheses (`… (R-PROJ-2).`), and the denial names `R-PROJ-2` itself.
fn exact_rule(rule: &'static str, reason: &str) -> (String, String) {
    if let Some(prefix) = rule.strip_suffix('*') {
        let r = reason.trim().trim_end_matches('.');
        if let Some(open) = r.rfind(" (")
            && let Some(id) = r[open + 2..].strip_suffix(')')
            && id.starts_with(prefix)
            && id.len() > prefix.len()
        {
            return (id.to_string(), r[..open].to_string());
        }
    }
    (rule.to_string(), reason.to_string())
}

/// The PreToolUse handler.
pub(crate) fn pre_tool_use(c: &Call) -> HookOutput {
    let tool = c.input.tool_name.as_deref().map(str::trim).unwrap_or("");
    let answer = match tool {
        "Bash" | "PowerShell" | "Monitor" => bash(c, tool),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => write(c),
        "Read" | "Grep" | "Glob" => read(c, tool),
        "Agent" | "Task" => launch::agent(c),
        "Workflow" => launch::workflow(c),
        "SendMessage" => send_message(c),
        t if t.starts_with("mcp__") => mcp(c, t),
        _ => Answer::pass(),
    };
    answer.into_output()
}

/// The name of a command word: the basename, lowercased, without `.exe`, `.cmd` or `.bat`.
pub(crate) fn command_name(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word).to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(stem) = base.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    base
}

/// The words of a `caster` command after the global options before them ([`caster_op::GLOBAL_FLAGS`], each with its
/// value: `-C <dir>`, `--project=<dir>`, `-C<dir>`, `--json` ...), and the project directory when `-C` or
/// `--project` gives one (the last one given). An option before the first word that caster does not have is skipped
/// alone.
pub(crate) fn caster_words(seg: &Segment) -> Option<(Vec<&str>, Option<&str>)> {
    let first = seg.argv.first()?;
    if command_name(first) != "caster" {
        return None;
    }
    let mut words = Vec::new();
    let mut dir = None;
    let mut i = 1;
    while i < seg.argv.len() {
        let w = seg.argv[i].as_str();
        i += 1;
        if !words.is_empty() || !w.starts_with('-') || w == "-" {
            words.push(w);
            continue;
        }
        // The global option a word names, and the value joined to it (`--project=d`, `-Cd`, `-C=d`).
        let option = caster_op::GLOBAL_FLAGS.iter().find_map(|(flag, takes)| {
            if w == *flag {
                return Some((*flag, *takes, None));
            }
            let rest = w.strip_prefix(flag)?;
            let short = flag.len() == 2;
            let joined = if short {
                rest.strip_prefix('=').unwrap_or(rest)
            } else {
                rest.strip_prefix('=')?
            };
            Some((*flag, *takes, Some(joined)))
        });
        let Some((flag, takes, joined)) = option else {
            continue;
        };
        if !takes {
            continue;
        }
        let value = match joined {
            Some(v) => Some(v),
            None => {
                i += 1;
                seg.argv.get(i - 1).map(String::as_str)
            }
        };
        if flag == "-C" || flag == "--project" {
            dir = value;
        }
    }
    Some((words, dir))
}

/// The ID of `caster lane setup --id <ID>`, when the segment is one.
pub(crate) fn lane_setup_id(seg: &Segment) -> Option<String> {
    let (words, _) = caster_words(seg)?;
    if words.len() < 2 || words[0] != "lane" || words[1] != "setup" {
        return None;
    }
    let rest = &words[2..];
    rest.iter().enumerate().find_map(|(i, w)| {
        if let Some(v) = w.strip_prefix("--id=") {
            return Some(v.to_string());
        }
        (*w == "--id")
            .then(|| rest.get(i + 1).map(|v| (*v).to_string()))
            .flatten()
    })
}

/// Whether a segment is a `git … commit` that does not name a hooks dir (`-c core.hooksPath=`): the commit a lane
/// should make through `caster lane commit`.
fn plain_git_commit(seg: &Segment) -> bool {
    let Some(first) = seg.argv.first() else { return false };
    if command_name(first) != "git" {
        return false;
    }
    let call = parse_git(&seg.argv);
    call.subcommand.as_deref() == Some("commit")
        && !call
            .globals
            .iter()
            .any(|g| matches!(g, GitGlobal::Config { key, .. } if key.eq_ignore_ascii_case("core.hooksPath")))
}

fn bash(c: &Call, tool: &str) -> Answer {
    let ti = c.input.tool_input.as_ref();
    let Some(command) = ti.and_then(|v| v.get("command")).and_then(Value::as_str) else {
        return Answer::pass();
    };
    let shell = if tool == "PowerShell" {
        Shell::PowerShell
    } else {
        Shell::Sh
    };
    let background = util::bool_field(ti, "run_in_background");
    let segments = lex::split(command, shell).unwrap_or_default();
    let spec = c.spec();
    let worktree = caster_io::fsx::worktree_root(&c.cwd);
    let branch = worktree.as_deref().and_then(|w| util::head_of(w).0);
    let mut bc = BashContext::default();
    bc.cwd = Some(&c.cwd);
    bc.branch = branch.as_deref();
    let canon: &dyn Fn(&Path) -> Option<PathBuf> = &util::canon;
    bc.canon = Some(canon);
    let read = |p: &Path| util::read_script(&c.cwd, p);
    bc.read_script_file = Some(&read);
    let answer = from_verdict(engine(|| check_bash_with(&spec, command, shell, background, &bc)));
    if !answer.is_pass() {
        return answer;
    }

    // A lane commits through `caster lane commit`, which pins the main checkout's hooks and writes the trailers.
    if c.role == Role::Lane && segments.iter().any(plain_git_commit) {
        let id = c
            .ops()
            .zip(c.agent_id())
            .and_then(|(ops, agent)| files::lane_of_agent(&files::read_lanes(ops), agent).and_then(|l| l.id.clone()))
            .unwrap_or_else(|| "<ID>".to_string());
        return Answer::deny(denial(
            "R-GIT-02",
            "a lane commits through the project gate with the main checkout's hooks and the slice trailers; a plain \
             `git commit` in a worktree can skip both",
            Some(&format!("caster lane commit {id} -m \"<summary>\"")),
        ));
    }

    // The lane's own first command completes its record when SubagentStart could not match the pending launch.
    if c.degraded.is_none()
        && let Some(agent) = c.agent_id()
        && let Some(id) = segments.iter().find_map(lane_setup_id)
    {
        launch::complete_lane_setup(c, agent, &id);
    }
    answer
}

fn write(c: &Call) -> Answer {
    let ti = c.input.tool_input.as_ref();
    let Some(path) = util::str_field(ti, &["file_path", "notebook_path", "path"]) else {
        return Answer::pass();
    };
    let spec = c.spec();
    from_verdict(engine(|| check_path(&spec, path, &c.cwd, Access::Write, &util::canon)))
}

/// The literal directory part of a glob, before its first metacharacter.
fn glob_base(pattern: &str) -> &str {
    match pattern.find(['*', '?', '[', '{']) {
        None => pattern,
        Some(i) => match pattern[..i].rfind(['/', '\\']) {
            Some(slash) => &pattern[..slash],
            None => "",
        },
    }
}

fn read(c: &Call, tool: &str) -> Answer {
    let ti = c.input.tool_input.as_ref();
    let spec = c.spec();
    let cwd_text = util::display(&c.cwd);
    let mut paths: Vec<String> = Vec::new();
    match tool {
        "Read" => paths.extend(util::str_field(ti, &["file_path", "path"]).map(str::to_string)),
        "Grep" => paths.push(util::str_field(ti, &["path"]).unwrap_or(&cwd_text).to_string()),
        _ => {
            let base = util::str_field(ti, &["path"]).unwrap_or(&cwd_text).to_string();
            if let Some(pattern) = util::str_field(ti, &["pattern"]) {
                let lit = glob_base(pattern);
                if !lit.is_empty() {
                    let joined = if Path::new(lit).is_absolute() || lit.starts_with('~') {
                        lit.to_string()
                    } else {
                        util::display(&Path::new(&base).join(lit))
                    };
                    paths.push(joined);
                }
                if Path::new(pattern).is_absolute() || pattern.starts_with('~') {
                    paths.push(pattern.to_string());
                }
            }
            paths.push(base);
        }
    }
    // The Grep and Glob tools read every file below their directory: an ancestor of a secret path is refused too.
    let access = if tool == "Read" { Access::Read } else { Access::Search };
    for p in &paths {
        let a = from_verdict(engine(|| check_path(&spec, p, &c.cwd, access, &util::canon)));
        if !a.is_pass() {
            return a;
        }
    }
    if role::reads_blind(c.role) && tool == "Grep" {
        let a = blind_search(c, &spec, ti);
        if !a.is_pass() {
            return a;
        }
    }
    if c.role == Role::Orchestrator && tool == "Read" {
        return long_read(c, ti);
    }
    Answer::pass()
}

/// R-REV-02 for searches: a reviewer's or digest's Grep over a tree that holds the reviews, the decisions or the
/// ops dir would show their text, unless its `glob` or `type` keeps to code files.
fn blind_search(c: &Call, spec: &caster_policy::PolicySpec, ti: Option<&Value>) -> Answer {
    if filter_keeps_to_code(ti) {
        return Answer::pass();
    }
    let root = match util::str_field(ti, &["path"]) {
        Some(p) => {
            let p = Path::new(p);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                c.cwd.join(p)
            }
        }
        None => c.cwd.clone(),
    };
    let r = &spec.roots;
    let mut blind: Vec<PathBuf> = Vec::new();
    let anchors: Vec<PathBuf> = [Some(r.repo.clone()), r.integration.clone()]
        .into_iter()
        .flatten()
        .collect();
    let tops: Vec<PathBuf> = [r.worktree.clone(), r.integration.clone(), Some(r.repo.clone())]
        .into_iter()
        .flatten()
        .collect();
    for p in [&r.reviews, &r.decisions].into_iter().flatten() {
        blind.push(p.clone());
        for a in &anchors {
            if let Ok(rel) = p.strip_prefix(a) {
                for t in &tops {
                    blind.push(t.join(rel));
                }
            }
        }
    }
    blind.extend(r.ops.clone());
    let hit = blind
        .iter()
        .filter(|b| b.exists())
        .find(|b| util::within(b, &root) && !util::same_place(b, &root));
    match hit {
        Some(b) => Answer::deny(denial(
            "R-REV-02",
            &format!(
                "a review never reads other reviews, the decisions or the ops dir, and a search of `{}` would show `{}`",
                util::display(&root),
                util::rel_display(b, &root)
            ),
            Some("Grep a narrower path such as src/, or pass a glob or type for code files"),
        )),
        None => Answer::pass(),
    }
}

/// Whether a Grep's `glob` or `type` keeps it to files that cannot be reviews, decisions or ops records (those
/// are Markdown, JSON and text).
fn filter_keeps_to_code(ti: Option<&Value>) -> bool {
    const BLIND_EXT: &[&str] = &["md", "markdown", "json", "jsonl", "txt", "log", "toml", "*"];
    if let Some(t) = util::str_field(ti, &["type"]) {
        let t = t.to_ascii_lowercase();
        return !BLIND_EXT.contains(&t.as_str()) && t != "all";
    }
    let Some(glob) = util::str_field(ti, &["glob"]) else {
        return false;
    };
    let last = glob.rsplit(['/', '\\']).next().unwrap_or(glob);
    let Some((_, ext)) = last.rsplit_once('.') else {
        return false;
    };
    let exts: Vec<String> = ext
        .trim_matches(['{', '}'])
        .split(',')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .collect();
    !exts.is_empty()
        && exts
            .iter()
            .all(|e| !e.is_empty() && !BLIND_EXT.contains(&e.as_str()) && !e.contains(['*', '?', '[']))
}

/// File types the Read tool shows as media, not as lines of text.
const MEDIA_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "pdf", "ipynb"];

/// R-CTX-01 for the orchestrator's Read: a file longer than `orchestrator.max_read_lines`, read without a
/// `limit` at or under it, is denied (or asked, in `warn` mode).
fn long_read(c: &Call, ti: Option<&Value>) -> Answer {
    let cfg = &c.project.config.orchestrator;
    if c.degraded.is_some() || cfg.context_guard == ContextGuard::Off {
        return Answer::pass();
    }
    let max = cfg.max_read_lines.max(1);
    let limit = ti.and_then(|v| v.get("limit")).and_then(Value::as_u64);
    if limit.is_some_and(|l| l <= u64::from(max)) {
        return Answer::pass();
    }
    let Some(raw) = util::str_field(ti, &["file_path", "path"]) else {
        return Answer::pass();
    };
    let path = {
        let p = Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            c.cwd.join(p)
        }
    };
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if MEDIA_EXT.contains(&ext.as_str()) {
        return Answer::pass();
    }
    let Some(lines) = count_lines_over(&path, u64::from(max)) else {
        return Answer::pass();
    };
    let reason = format!(
        "`{}` has more than {max} lines ({lines}+); reading it whole fills the orchestrator's context",
        util::rel_display(&path, &c.cwd)
    );
    let hint = format!("Read with offset and a limit of {max} lines or fewer, or ask caster:digest");
    match cfg.context_guard {
        ContextGuard::Warn => Answer::ask(denial("R-CTX-01", &reason, Some(&hint))),
        _ => Answer::deny(denial("R-CTX-01", &reason, Some(&hint))),
    }
}

/// The number of lines read before the count passed `max` (`None` when the file has `max` lines or fewer, or
/// cannot be read). Reads at most 64 MiB.
fn count_lines_over(path: &Path, max: u64) -> Option<u64> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut lines = 0u64;
    let mut total = 0u64;
    let mut last = b'\n';
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        total += n as u64;
        lines += buf[..n].iter().filter(|b| **b == b'\n').count() as u64;
        last = buf[n - 1];
        if lines > max || total > 64 * 1024 * 1024 {
            return (lines > max).then_some(lines);
        }
    }
    if total > 0 && last != b'\n' {
        lines += 1;
    }
    (lines > max).then_some(lines)
}

/// R-WF-01: SendMessage only to a recorded Agent lane or a known session.
fn send_message(c: &Call) -> Answer {
    let ti = c.input.tool_input.as_ref();
    let to = util::str_field(ti, &["to", "recipient", "target", "agent_id", "name"]).unwrap_or("");
    let (lanes, sessions) = match c.ops() {
        Some(ops) => (files::read_lanes(ops), files::read_sessions(ops)),
        None => (Vec::new(), files::SessionsFile::default()),
    };
    if let Some(l) = files::find_lane(&lanes, to) {
        if l.kind == LaneKind::Workflow {
            return Answer::deny(denial(
                "R-WF-01",
                &format!(
                    "`{to}` is a workflow agent{}: a message forks a second live copy that writes the same worktree",
                    l.id.as_deref().map(|i| format!(" of {i}")).unwrap_or_default()
                ),
                Some("the Workflow tool with resumeFromRunId"),
            ));
        }
        return Answer::pass();
    }
    if known_session(&sessions, to) {
        return Answer::pass();
    }
    let reason = if to.is_empty() {
        "the message names no target".to_string()
    } else {
        format!("`{to}` is not a recorded caster agent or session")
    };
    let text = denial("R-WF-01", &reason, Some("the relaunch action of `caster recover`"));
    if c.role == Role::Interactive {
        Answer::ask(text)
    } else {
        Answer::deny(text)
    }
}

/// Whether a target names a session of `sessions.json`: its ID, or an unambiguous prefix of 8 characters or more.
fn known_session(f: &files::SessionsFile, to: &str) -> bool {
    let to = to.trim();
    if to.is_empty() {
        return false;
    }
    if f.get(to).is_some() {
        return true;
    }
    to.len() >= 8 && f.sessions.iter().filter(|s| s.session_id.starts_with(to)).count() == 1
}

/// The caster tool of an MCP tool name: `mcp__plugin_caster_<server>__<tool>` (or a server registered by hand as
/// `caster` or `caster_<name>`).
pub(crate) fn caster_mcp_tool(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    let ours = server == "caster" || server.starts_with("caster_") || server.starts_with("plugin_caster_");
    (ours && !tool.is_empty()).then_some(tool)
}

/// The caster tools an agent role reaches only from an engine step's session, whose role a step token registered
/// (engine §5, §7): there the engine reads the step's final message and resumes it with the answers. A subagent of
/// an interactive session gets the tool's usual answer, which denies it.
pub(crate) const STEP_ONLY_TOOLS: &[&str] = &["ask_add"];

/// MCP role gating (§9): the tool's `McpMeta.roles` must allow the role, and a tool of [`STEP_ONLY_TOOLS`] reaches an
/// agent role only in an engine step's session (`CASTER_ENGINE_STEP`, with which the role resolves only through the
/// step's registration).
fn mcp(c: &Call, name: &str) -> Answer {
    let Some(tool) = caster_mcp_tool(name) else {
        return Answer::pass();
    };
    let Some(meta) = c.deps.registry.mcp_tool(tool).and_then(|e| e.mcp) else {
        return Answer::pass();
    };
    let outside_step =
        STEP_ONLY_TOOLS.contains(&tool) && role::is_subagent(c.role) && role::engine_step(&c.ctx.env).is_none();
    if meta.allows(c.role) && !outside_step {
        return Answer::pass();
    }
    let rule = if role::reads_blind(c.role) { "R-REV-02" } else { "MCP" };
    let who = match role::caster_agent(c.agent_type().unwrap_or("")) {
        Some(_) => c.agent_type().unwrap_or("").to_string(),
        None => c.role.as_str().to_string(),
    };
    Answer::deny(denial(
        rule,
        &format!("the caster tool `{tool}` is not available to {who} (MCP role gating)"),
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(cmd: &str) -> Vec<Segment> {
        lex::split(cmd, Shell::Sh).unwrap()
    }

    #[test]
    fn lane_setup_ids_are_read_from_the_command() {
        assert_eq!(
            seg("caster lane setup --id G1-S2")
                .iter()
                .find_map(lane_setup_id)
                .as_deref(),
            Some("G1-S2")
        );
        assert_eq!(
            seg("caster --json lane setup /x --id=G1-S2")
                .iter()
                .find_map(lane_setup_id)
                .as_deref(),
            Some("G1-S2")
        );
        assert_eq!(
            seg("cd x && caster -C . lane setup --id D1")
                .iter()
                .find_map(lane_setup_id)
                .as_deref(),
            Some("D1")
        );
        assert_eq!(seg("caster lane plan G1-S2").iter().find_map(lane_setup_id), None);
        assert_eq!(
            seg("echo caster lane setup --id G1").iter().find_map(lane_setup_id),
            None
        );
    }

    /// `caster_words` reads caster's global options from `caster_op::GLOBAL_FLAGS` (SEC.d): every value-taking one
    /// takes its value, separate or joined, and `-C` and `--project` give the directory.
    #[test]
    fn caster_words_skip_global_options_by_the_table() {
        let read = |cmd: &str| {
            let segs = seg(cmd);
            caster_words(&segs[0]).map(|(w, d)| {
                (
                    w.iter().map(|x| (*x).to_string()).collect::<Vec<_>>(),
                    d.map(str::to_string),
                )
            })
        };
        let words = |ws: &[&str]| ws.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(
            read("caster --timings --contract 2 -Cwt --format json lane commit G1"),
            Some((words(&["lane", "commit", "G1"]), Some("wt".into())))
        );
        assert_eq!(
            read("caster -C=a --project=b --config c --yes lane setup --id D1"),
            Some((words(&["lane", "setup", "--id", "D1"]), Some("b".into())))
        );
        assert_eq!(
            read("caster --contract lane commit G1"),
            Some((words(&["commit", "G1"]), None)),
            "a value-taking option takes the next word"
        );
        assert_eq!(read("git commit"), None);
        assert_eq!(
            seg("caster --config cfg -C wt lane setup --id G1-S9")
                .iter()
                .find_map(lane_setup_id)
                .as_deref(),
            Some("G1-S9")
        );
    }

    #[test]
    fn plain_commits_are_told_from_pinned_ones() {
        assert!(seg("git commit -m x").iter().any(plain_git_commit));
        assert!(seg("git -C wt commit -am x").iter().any(plain_git_commit));
        assert!(
            !seg("git -c core.hooksPath=/r/.caster/hooks commit -m x")
                .iter()
                .any(plain_git_commit)
        );
        assert!(!seg("git status").iter().any(plain_git_commit));
        assert!(!seg("caster lane commit G1 -m x").iter().any(plain_git_commit));
    }

    #[test]
    fn mcp_names_are_ours_only_with_the_caster_server() {
        assert_eq!(caster_mcp_tool("mcp__plugin_caster_team__status"), Some("status"));
        assert_eq!(caster_mcp_tool("mcp__caster__next"), Some("next"));
        assert_eq!(caster_mcp_tool("mcp__plugin_other_x__status"), None);
        assert_eq!(caster_mcp_tool("mcp__plugin_caster_team__"), None);
    }

    #[test]
    fn grep_filters_that_keep_to_code() {
        let v = |j: Value| filter_keeps_to_code(Some(&j));
        assert!(v(serde_json::json!({"type": "rust"})));
        assert!(!v(serde_json::json!({"type": "md"})));
        assert!(v(serde_json::json!({"glob": "**/*.rs"})));
        assert!(v(serde_json::json!({"glob": "src/*.{ts,tsx}"})));
        assert!(!v(serde_json::json!({"glob": "*.{rs,md}"})));
        assert!(!v(serde_json::json!({"glob": "**/*"})));
        assert!(!v(serde_json::json!({})));
    }

    #[test]
    fn project_rules_are_named_exactly() {
        let (rule, reason) = exact_rule("R-PROJ-*", "Load tests run in a quiet window (R-PROJ-2).");
        assert_eq!(
            (rule.as_str(), reason.as_str()),
            ("R-PROJ-2", "Load tests run in a quiet window")
        );
        let (rule, reason) = exact_rule("R-PROJ-*", "no id here.");
        assert_eq!((rule.as_str(), reason.as_str()), ("R-PROJ-*", "no id here."));
        assert_eq!(exact_rule("R-GIT-01", "x (R-GIT-02)").0, "R-GIT-01");
    }

    #[test]
    fn glob_bases_stop_before_metacharacters() {
        assert_eq!(glob_base("docs/process/reviews/*.md"), "docs/process/reviews");
        assert_eq!(glob_base("**/*.rs"), "");
        assert_eq!(glob_base("src/lib.rs"), "src/lib.rs");
    }

    #[test]
    fn line_counts_stop_early() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("f.txt");
        std::fs::write(&p, "a\nb\nc").unwrap();
        assert_eq!(count_lines_over(&p, 3), None);
        assert_eq!(count_lines_over(&p, 2), Some(3));
        assert_eq!(count_lines_over(&tmp.path().join("missing"), 1), None);
    }
}
