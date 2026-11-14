//! `caster run <ID> --executor N` (architecture §12.3): a foreground, blocking run that holds the run lock.
//!
//! 1. It refuses during a hold.
//! 2. It refuses a brief that is not committed on the integration branch, that fails the lint, or that leaks
//!    (BR008), a sandbox whose guard is not installed, and an environment in which a variable leaks.
//! 3. It takes `<ops>/runs/<N>/<ID>.lock` (`{pid, started_at, host}`) before it touches the clone: a live holder
//!    on this host, or any holder on another host, refuses with `RUN_ACTIVE`, and so does a live lock of another
//!    slice on the same executor (its runs share one clone); a dead holder's lock is taken over and noted in the
//!    stream. Then it puts the clone on `<N>/<ID>` and refuses a visible tree that leaks.
//! 4. It renders the executor brief into `<clone>/<scratch>/brief.md` and starts the adapter's command in the
//!    clone with the scrubbed environment and a timeout, reading the output as UTF-8 (lossy).
//! 5. It writes the stream to `<ops>/runs/<N>/<ID>.jsonl` as it arrives and, at the end, `<ID>.summary.json`.
//!    A line that matches a secret pattern is withheld from both.
//! 6. It records `executor.run` in the ledger and removes the lock.

use crate::adapters::{AdapterOpts, adapter_with};
use crate::childenv::child_env;
use crate::install::resolve_cli;
use crate::paths::{host, kind_of, machine_entry, runs_dir, scratch_rel};
use crate::sandbox::prepare_branch;
use crate::stream::{LAST_MESSAGE_MAX, cut};
use crate::{Check, ChildEnv, ExecEnv, Executor, RunMeta, RunRequest, leak};
use caster_contracts::adopt::CheckStatus;
use caster_contracts::exec::{ExecEvent, ExecutorFetch, RunLock, RunSummary};
use caster_contracts::flow::{AcceptanceKind, Brief};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::{Event, ExecutorRunEvent, Role, Source};
use caster_contracts::{CasterError, ErrorCode};
use caster_formats::brief::{BR008, LintCtx};
use caster_io::gitx::Git;
use caster_op::{Ctx, ProjectHandle};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The run's timeout when the caller gives none.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120 * 60);

/// How long the output pipes may stay open after the CLI ended (a grandchild may still hold them).
const PIPE_GRACE: Duration = Duration::from_secs(3);

/// The stderr kept for the summary when the stream says nothing, in bytes.
const STDERR_TAIL: usize = 4096;

/// The directory of the integration branch: `git.integration_worktree` when set, else the main checkout.
fn integration_dir(p: &ProjectHandle) -> PathBuf {
    let w = p.config.git.integration_worktree.trim();
    if w.is_empty() {
        return p.main_root.clone();
    }
    let path = PathBuf::from(w);
    if path.is_absolute() {
        path
    } else {
        p.main_root.join(path)
    }
}

/// The brief of `id` as committed on the integration branch, or `BRIEF_UNCOMMITTED`.
pub(crate) fn committed_brief_text(ctx: &Ctx, id: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let cfg = &p.config;
    let rel = format!("{}/{id}.md", cfg.paths.briefs.trim().trim_end_matches('/'));
    let g = Git::open_with(&integration_dir(p), crate::git::git_env(ctx))?;
    g.show_file(&cfg.git.integration_branch, &rel)?.ok_or_else(|| {
        CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("the brief {rel} is not committed on {}", cfg.git.integration_branch),
        )
        .with_run(&format!("caster brief commit {id}"))
    })
}

/// The executor a committed brief names in its meta comment, unless it names the primary.
pub(crate) fn brief_executor(ctx: &Ctx, id: &str) -> Option<String> {
    let text = committed_brief_text(ctx, id).ok()?;
    let b = caster_formats::brief::parse(&text).ok()?;
    let e = b.executor.trim();
    (!e.is_empty() && e != caster_formats::brief::DEFAULT_EXECUTOR).then(|| e.to_string())
}

/// The committed brief, parsed and linted as this executor's brief: lint findings refuse with `BRIEF_LINT`,
/// leaks with `BRIEF_LEAK`.
fn checked_brief(ctx: &Ctx, env: &ExecEnv, id: &SliceId) -> Result<Brief, CasterError> {
    let p = ctx.project()?;
    let text = committed_brief_text(ctx, &id.raw)?;
    let b = caster_formats::brief::parse(&text).map_err(|e| {
        CasterError::new(
            ErrorCode::BriefLint,
            format!("the brief {} does not parse: {e}", id.raw),
        )
    })?;
    let grammar = caster_core::ids::IdGrammar::from_cfg(&p.config.ids)?;
    let is_id = |s: &str| grammar.is_id(s);
    let extras = leak::extras(ctx, env);
    let mut lc = LintCtx::new(&is_id);
    lc.file_id = Some(&id.raw);
    lc.executor = Some(&env.project);
    lc.forbidden = &extras;
    let findings = caster_formats::brief::lint(&b, &p.config.brief, &lc);
    if !findings.is_empty() {
        let leaks = findings.iter().any(|f| f.rule == BR008);
        let list: Vec<String> = findings
            .iter()
            .take(6)
            .map(|f| format!("{} {}", f.rule, f.message))
            .collect();
        let code = if leaks {
            ErrorCode::BriefLeak
        } else {
            ErrorCode::BriefLint
        };
        return Err(CasterError::new(
            code,
            format!("the brief {} fails the lint: {}", id.raw, list.join("; ")),
        )
        .with_run(&format!("caster brief lint {} --executor {}", id.raw, env.name)));
    }
    Ok(b)
}

/// The executor brief, rendered from `executors/brief.md.j2`.
pub(crate) fn render_brief(b: &Brief, branch: &str, scratch: &str) -> Result<String, CasterError> {
    let mut body = String::new();
    for s in &b.sections {
        if s.name.is_empty() {
            body.push_str(s.body.trim_end());
        } else {
            body.push_str(&format!("## {}\n{}", s.name, s.body.trim_end()));
        }
        body.push_str("\n\n");
    }
    let run: Vec<&str> = b
        .acceptance
        .iter()
        .filter(|a| a.kind == AcceptanceKind::Run)
        .map(|a| a.text.as_str())
        .collect();
    let tctx = caster_templates::TemplateCtx::new()
        .with("id", json!(b.id))
        .with("title", json!(b.title))
        .with("body", json!(body))
        .with("branch", json!(branch))
        .with("run", json!(run))
        .with("scratch", json!(scratch));
    caster_templates::render("executors/brief.md.j2", &tctx)
}

/// The run lock while it is held; dropping it removes the file when it is still this run's.
struct LockGuard {
    path: PathBuf,
    pid: u32,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let ours = caster_io::opsfs::read_json::<RunLock>(&self.path).is_some_and(|l| l.pid == self.pid);
        if ours {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Whether a run lock may still be held: its process is alive on this machine, or it was taken on another
/// machine, where its process cannot be checked.
pub(crate) fn lock_live(held: &RunLock, this_host: &str) -> bool {
    let local = held.host.trim().is_empty() || held.host.trim().eq_ignore_ascii_case(this_host);
    !local || caster_io::proc::pid_alive(held.pid)
}

/// The refusal for a live lock of `what`.
fn active(what: &str, held: &RunLock, this_host: &str) -> CasterError {
    let host = held.host.trim();
    let at = if host.is_empty() || host.eq_ignore_ascii_case(this_host) {
        String::new()
    } else {
        format!(" on {host}")
    };
    CasterError::new(
        ErrorCode::RunActive,
        format!(
            "{what} is active (pid {}{at}, since {})",
            held.pid,
            held.started_at.to_rfc3339()
        ),
    )
}

/// Takes `<runs>/<ID>.lock` under the ops lock. Every run of an executor works in its one clone, so a live lock
/// of any slice on the same executor refuses too. Returns the guard and, when a dead holder's lock of this slice
/// was taken over, a note.
fn take_lock(ctx: &Ctx, ops: &Path, runs: &Path, id: &str) -> Result<(LockGuard, Option<String>), CasterError> {
    let file = format!("{id}.lock");
    let path = runs.join(&file);
    let this_host = host(ctx);
    let _ops = caster_io::opsfs::lock(ops)?;
    if let Ok(rd) = std::fs::read_dir(runs) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(other) = name.strip_suffix(".lock").filter(|_| name != file) else {
                continue;
            };
            if let Some(held) = caster_io::opsfs::read_json::<RunLock>(&e.path())
                && lock_live(&held, &this_host)
            {
                return Err(active(
                    &format!("a run of {other} on the same executor"),
                    &held,
                    &this_host,
                ));
            }
        }
    }
    let mut note = None;
    if let Some(held) = caster_io::opsfs::read_json::<RunLock>(&path) {
        if lock_live(&held, &this_host) {
            return Err(active(&format!("a run of {id}"), &held, &this_host));
        }
        note = Some(format!(
            "took over the run lock of pid {}, which is no longer running",
            held.pid
        ));
    } else if path.exists() {
        note = Some("replaced an unreadable run lock".to_string());
    }
    let mut lock = RunLock::default();
    lock.pid = std::process::id();
    lock.started_at = ctx.now();
    lock.host = this_host;
    caster_io::opsfs::write_json(&path, &lock)?;
    Ok((LockGuard { path, pid: lock.pid }, note))
}

/// Refuses during a hold.
fn refuse_hold(p: &ProjectHandle) -> Result<(), CasterError> {
    let ledger = caster_io::ledger::Ledger::open(&p.ops_dir)?;
    let mut f = caster_io::ledger::Filter::default();
    f.kinds = vec!["owner.act".into()];
    let lines = ledger.read(&f)?;
    let hold = caster_core::owner::hold_state(&lines);
    if hold.active {
        let why = hold.reason.map(|r| format!(": {r}")).unwrap_or_default();
        return Err(CasterError::new(
            ErrorCode::HoldActive,
            format!("the owner's hold is active{why}; nothing runs until `caster go`"),
        ));
    }
    Ok(())
}

/// Refuses a run whose sandbox is not ready: the adapter's failing preflight checks (the guard and its policy
/// installed, the vendor block present, the clone made). A CLI that was never logged in only warns: it fails by
/// itself, and its message lands in the summary.
fn refuse_unready(adapter: &dyn Executor, env: &ExecEnv) -> Result<(), CasterError> {
    let failed: Vec<Check> = adapter
        .preflight(env)
        .into_iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .collect();
    let Some(first) = failed.first() else {
        return Ok(());
    };
    let list: Vec<String> = failed.iter().map(|c| format!("{} {}", c.id, c.message)).collect();
    let mut e = CasterError::new(
        ErrorCode::ExecutorFailed,
        format!("the sandbox of executor {} is not ready: {}", env.name, list.join("; ")),
    );
    if let Some(fix) = &first.fix {
        e = e.with_run(fix);
    }
    Err(e)
}

/// Refuses an environment in which a variable would show the executor a forbidden term: a primary path or a
/// static term in a `path_extra` or `env_pass` value, say. The message names the variables, never their values.
fn refuse_env_leaks(ctx: &Ctx, env: &ExecEnv, child: &ChildEnv) -> Result<(), CasterError> {
    let bad: Vec<&str> = child
        .vars
        .iter()
        .filter(|(k, v)| !leak::scan(ctx, env, "", &format!("{k}={v}")).is_empty())
        .map(|(k, _)| k.as_str())
        .collect();
    if bad.is_empty() {
        return Ok(());
    }
    Err(CasterError::new(
        ErrorCode::BriefLeak,
        format!(
            "executor {}: the variables {} would show it a forbidden term; change path_extra or env_pass",
            env.name,
            bad.join(", ")
        ),
    ))
}

/// A line of the stream, as it goes to the JSONL: as read, or withheld when it matches a secret pattern.
fn stream_line(line: &str) -> (String, bool) {
    let hits = caster_formats::secrets::scan(line);
    match hits.first() {
        None => (line.to_string(), false),
        Some(h) => (json!({"type": "caster.withheld", "class": h.class}).to_string(), true),
    }
}

/// A text for the summary, or a fixed note when it matches a secret pattern.
fn safe_text(text: &str) -> String {
    match caster_formats::secrets::scan(text).first() {
        None => text.to_string(),
        Some(h) => format!("(withheld: it matched a secret pattern, {})", h.class),
    }
}

/// Kills a child and, best effort, the processes it started.
fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    #[cfg(windows)]
    let tree = ("taskkill", vec!["/PID", pid.as_str(), "/T", "/F"]);
    #[cfg(not(windows))]
    let tree = ("pkill", vec!["-KILL", "-P", pid.as_str()]);
    let mut cmd = Command::new(tree.0);
    cmd.args(&tree.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    caster_io::proc::hide_window(&mut cmd);
    if let Ok(mut killer) = cmd.spawn() {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match killer.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = killer.kill();
    }
    let _ = child.kill();
}

/// What the stream reader collected.
#[derive(Default)]
struct Collected {
    events: Vec<ExecEvent>,
}

/// Starts the CLI, streams its output to `jsonl`, and waits with the timeout. Returns the events, the exit code
/// (none when killed), whether it timed out, and the tail of stderr.
fn spawn_and_stream(
    adapter: Arc<dyn Executor>,
    mut cmd: Command,
    jsonl: &Path,
    note: Option<String>,
    timeout: Duration,
) -> Result<(Vec<ExecEvent>, Option<i32>, bool, String), CasterError> {
    let mut file = std::fs::File::create(jsonl)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot write {}: {}", jsonl.display(), e.kind())))?;
    if let Some(n) = note {
        let _ = writeln!(file, "{}", json!({"type": "caster.note", "text": n}));
    }
    caster_io::proc::hide_window(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        CasterError::new(
            ErrorCode::ExecutorFailed,
            format!("cannot start the executor CLI: {}", e.kind()),
        )
    })?;
    let collected = Arc::new(Mutex::new(Collected::default()));
    let (out_tx, out_done) = mpsc::channel::<()>();
    if let Some(stdout) = child.stdout.take() {
        let sink = Arc::clone(&collected);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(['\n', '\r']);
                if line.trim().is_empty() {
                    continue;
                }
                let (written, withheld) = stream_line(line);
                let _ = writeln!(file, "{written}");
                let _ = file.flush();
                if let Some(mut e) = adapter.parse_line(line) {
                    if withheld {
                        e.text = e.text.map(|t| safe_text(&t));
                        e.raw = None;
                    }
                    sink.lock().unwrap_or_else(|p| p.into_inner()).events.push(e);
                }
            }
            let _ = out_tx.send(());
        });
    } else {
        let _ = out_tx.send(());
    }
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (err_tx, err_done) = mpsc::channel::<()>();
    if let Some(mut stderr) = child.stderr.take() {
        let tail = Arc::clone(&tail);
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match stderr.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut t = tail.lock().unwrap_or_else(|p| p.into_inner());
                        t.extend_from_slice(&chunk[..n]);
                        let excess = t.len().saturating_sub(STDERR_TAIL);
                        t.drain(..excess);
                    }
                }
            }
            let _ = err_tx.send(());
        });
    } else {
        let _ = err_tx.send(());
    }
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(5);
    let (code, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) => {}
            Err(_) => break (None, false),
        }
        let now = Instant::now();
        if now >= deadline {
            kill_tree(&mut child);
            let _ = child.wait();
            break (None, true);
        }
        std::thread::sleep(nap.min(deadline - now));
        nap = (nap * 2).min(Duration::from_millis(200));
    };
    let _ = out_done.recv_timeout(PIPE_GRACE);
    let _ = err_done.recv_timeout(PIPE_GRACE);
    let events = std::mem::take(&mut collected.lock().unwrap_or_else(|p| p.into_inner()).events);
    let tail = String::from_utf8_lossy(&tail.lock().unwrap_or_else(|p| p.into_inner())).into_owned();
    Ok((events, code, timed_out, tail))
}

/// The hand-off note the executor wrote into its scratch dir, read as text (secrets withheld); not when it is a
/// link, or lies outside the clone through a linked directory.
fn read_handoff(clone: &Path, scratch: &str) -> Option<String> {
    let path = clone.join(scratch).join("handoff.md");
    let meta = leak::plain_file_inside(&path, clone)?;
    if meta.len() > 64 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    Some(safe_text(&text))
}

/// See the module docs.
pub(crate) fn run(ctx: &Ctx, req: &RunRequest) -> Result<RunSummary, CasterError> {
    let p = ctx.project()?;
    let env = &req.env;
    let kind = kind_of(ctx, &env.name);
    let aopts = AdapterOpts {
        fields: machine_entry(ctx, &env.name)
            .map(|e| e.fields.clone())
            .unwrap_or_default(),
        ..AdapterOpts::default()
    };
    let adapter: Arc<dyn Executor> = Arc::from(adapter_with(&kind, aopts).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: unknown kind {kind}", env.name),
        )
    })?);
    refuse_hold(p)?;
    let brief = checked_brief(ctx, env, &req.id)?;
    refuse_unready(adapter.as_ref(), env)?;
    let child = child_env(ctx, env)?;
    refuse_env_leaks(ctx, env, &child)?;

    // The lock comes before anything touches the clone, which every run of this executor shares.
    let runs = runs_dir(&p.ops_dir, &env.name);
    std::fs::create_dir_all(&runs)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot create {}: {}", runs.display(), e.kind())))?;
    let (lock, note) = take_lock(ctx, &p.ops_dir, &runs, &req.id.raw)?;
    let branch = prepare_branch(ctx, env, &req.id)?;
    let leaks = leak::scan_tree(ctx, env)?;
    if !leaks.is_empty() {
        let list: Vec<String> = leaks.iter().take(5).map(|f| f.message.clone()).collect();
        return Err(CasterError::new(
            ErrorCode::BriefLeak,
            format!("the clone's visible tree leaks: {}", list.join("; ")),
        )
        .with_run(&format!("caster executor clone {}", env.name)));
    }
    let scratch = scratch_rel(&p.config, &req.id.raw);
    let text = render_brief(&brief, &branch, &scratch)?;
    let rendered_leaks = leak::scan(ctx, env, "the rendered brief", &text);
    if !rendered_leaks.is_empty() {
        return Err(CasterError::new(
            ErrorCode::BriefLeak,
            format!("the rendered brief leaks: {}", rendered_leaks[0].message),
        ));
    }

    let brief_path = if req.brief.as_os_str().is_empty() {
        env.clone.join(&scratch).join("brief.md")
    } else {
        req.brief.clone()
    };
    if let Some(dir) = brief_path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot create {}: {}", dir.display(), e.kind())))?;
    }
    let _ = std::fs::remove_file(env.clone.join(&scratch).join("handoff.md"));
    caster_io::fsx::atomic_write(&brief_path, text.as_bytes())?;

    let mut run_req = req.clone();
    run_req.brief = brief_path;
    run_req.env.cli = resolve_cli(ctx, &kind, &env.cli);
    let mut cmd = adapter.command(&run_req)?;
    cmd.env_clear();
    cmd.envs(&child.vars);
    let timeout = if req.timeout.is_zero() {
        DEFAULT_TIMEOUT
    } else {
        req.timeout
    };
    let started = ctx.now();
    let jsonl = runs.join(format!("{}.jsonl", req.id.raw));
    let (events, exit, timed_out, stderr_tail) = spawn_and_stream(Arc::clone(&adapter), cmd, &jsonl, note, timeout)?;

    let meta = RunMeta {
        executor: env.name.clone(),
        id: req.id.raw.clone(),
        started_at: started,
        ended_at: Some(ctx.now()),
        exit,
        timed_out,
        branch_head: crate::git::rev(ctx, &env.clone, &format!("refs/heads/{branch}")).ok(),
    };
    let mut summary = adapter.summarize(&events, &meta);
    summary.last_message = cut(&safe_text(&summary.last_message), LAST_MESSAGE_MAX);
    if summary.last_message.trim().is_empty() && exit != Some(0) && !stderr_tail.trim().is_empty() {
        summary.last_message = cut(&safe_text(stderr_tail.trim()), LAST_MESSAGE_MAX);
    }
    if let Some(h) = read_handoff(&env.clone, &scratch) {
        let mut parsed = crate::stream::handoff_from_text(&h);
        if parsed.sha.is_empty()
            && let Some(old) = &summary.handoff
        {
            parsed.sha = old.sha.clone();
        }
        summary.handoff = Some(parsed);
    }
    let summary_path = runs.join(format!("{}.summary.json", req.id.raw));
    caster_io::opsfs::write_json(&summary_path, &summary)?;
    let mut ev = ExecutorRunEvent::default();
    ev.executor = env.name.clone();
    ev.id = req.id.raw.clone();
    ev.exit = exit;
    ev.timed_out = timed_out;
    ev.summary = Some(summary_path.to_string_lossy().into_owned());
    caster_io::ledger::Ledger::open(&p.ops_dir)?.append_at(
        ctx.now(),
        Event::ExecutorRun(ev),
        Source::cli("run", ctx.env.role_hint.unwrap_or(Role::Interactive)),
    )?;
    drop(lock);
    Ok(summary)
}

/// `executor fetch`'s output.
pub(crate) fn fetch_output(name: &str, id: &str, sha: String) -> ExecutorFetch {
    let mut out = ExecutorFetch::default();
    out.name = name.to_string();
    out.id = id.to_string();
    out.git_ref = crate::paths::fetched_ref(name, id);
    out.sha = sha;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_withholds_secret_lines() {
        let (line, withheld) = stream_line(r#"{"role":"assistant","content":"plain"}"#);
        assert!(!withheld);
        assert!(line.contains("plain"));
        let key = format!("-----BEGIN {} PRIVATE KEY-----", "RSA");
        let (line, withheld) = stream_line(&format!(r#"{{"role":"assistant","content":"{key}"}}"#));
        assert!(withheld);
        assert!(!line.contains("BEGIN"), "{line}");
        assert!(safe_text(&key).starts_with("(withheld"));
    }

    #[test]
    fn run_renders_a_neutral_brief() {
        let text = caster_testkit::brief_text("T5");
        let b = caster_formats::brief::parse(&text).unwrap();
        let out = render_brief(&b, "kimi/T5", "build/T5").unwrap();
        assert!(out.starts_with("# Task T5: Fixture slice T5"), "{out}");
        assert!(out.contains("## Goal\nAdd the fixture file for T5."));
        assert!(out.contains("`git status --short`"));
        assert!(out.contains("build/T5/handoff.md"));
        assert!(!out.contains("<!--"), "the meta comment stays behind");
        assert!(caster_formats::leak::scan(&out, &[]).is_empty());
    }
}
