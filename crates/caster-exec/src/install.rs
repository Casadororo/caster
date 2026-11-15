//! `executor install` (architecture §12.2, layer 4): one transaction into the executor home, outside the clone.
//!
//! - the guard copy and the vendor config's managed block (through the adapter);
//! - `guard-policy.json`, the executor's `GuardSpec`;
//! - `<home>/user/.gitconfig`: an identity for commits, `core.autocrlf=false`, an empty credential helper and
//!   `safe.directory=<clone>`;
//! - a launcher with the run's environment, to log the CLI in by hand;
//! - after the transaction, the PATH shim (links are not journaled) and the home's directories.
//!
//! Every text written passes the leak lint first, and a vendor config that would not parse with the block is
//! left untouched; if it does not parse after the write, the transaction is rolled back. The journal lives in
//! `<home>/caster/txn/`, so the backup of the vendor config (which may hold a key) never leaves the vendor home,
//! and the printed plan shows only the managed block's lines of that file.

use crate::adapters::{AdapterOpts, BLOCK, adapter_with, home_dirs, launcher_name, vendor_config};
use crate::childenv::child_env_with;
use crate::paths::{Resolved, caster_dir, journal_dir, policy_path, slashes, user_dir};
use crate::sandbox::guard_spec;
use crate::shim::{self, ShimTool};
use crate::{ExecEnv, leak};
use caster_contracts::adopt::TxnPlan;
use caster_contracts::exec::ExecutorInstall;
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::{Txn, WriteMode, managed_block};
use caster_op::Ctx;
use caster_policy::{Actor, PolicySpec};
use serde_json::json;
use std::path::Path;

/// What `install` is given besides the executor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstallOpts {
    /// The `caster-guard` to copy; by default the one beside the running executable.
    pub guard_bin: Option<std::path::PathBuf>,
}

/// The executor-side policy handed to the adapter: the executor actor with the guard's facts.
fn executor_policy(ctx: &Ctx, env: &ExecEnv) -> PolicySpec {
    let g = guard_spec(ctx, env);
    let mut p = PolicySpec::default();
    p.actor = Actor::Executor;
    p.remote = g.remote;
    p.integration = g.integration;
    p.hooks_path = g.hooks_path;
    p.denied_commands = g.denied_commands;
    p
}

/// The minimal git config of the child's home.
fn gitconfig(env: &ExecEnv) -> String {
    format!(
        "# Written by `caster executor install` (caster {}); re-run it instead of editing this file.\n\
         [user]\n\tname = {name}\n\temail = {name}@executor.invalid\n\
         [core]\n\tautocrlf = false\n\
         [credential]\n\thelper =\n\
         [safe]\n\tdirectory = {clone}\n",
        caster_templates::VERSION,
        name = env.name,
        clone = slashes(&env.clone),
    )
}

/// The launcher's text, with the run's environment (the shim about to be written included).
fn launcher(ctx: &Ctx, env: &ExecEnv, cli: &str, tools: &[ShimTool]) -> Result<String, CasterError> {
    let manifest = shim::ShimManifest { tools: tools.to_vec() };
    let child = child_env_with(ctx, env, Some(manifest.dirs()))?;
    let name = if cfg!(windows) {
        "executors/launcher.cmd.j2"
    } else {
        "executors/launcher.sh.j2"
    };
    let tctx = caster_templates::TemplateCtx::new()
        .with("version", json!(caster_templates::VERSION))
        .with("cli", json!(cli))
        .with("clone", json!(env.clone.to_string_lossy()))
        .with("env", json!(child.vars));
    caster_templates::render(name, &tctx)
}

/// The executable the launcher and `run` start: the CLI resolved on the primary's PATH (the first word of a
/// generic template), or as given when it does not resolve.
pub(crate) fn resolve_cli(ctx: &Ctx, kind: &str, cli: &str) -> String {
    let path = ctx.env.get("PATH").unwrap_or("").to_string();
    let find = |w: &str| {
        if Path::new(w).is_absolute() {
            return w.to_string();
        }
        which::which_in(w, Some(&path), &ctx.cwd)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| w.to_string())
    };
    if kind == "generic" {
        match crate::adapters::split_words(cli) {
            Ok(mut words) if !words.is_empty() => {
                words[0] = find(&words[0]);
                crate::adapters::join_words(&words)
            }
            _ => cli.to_string(),
        }
    } else {
        find(cli.trim())
    }
}

/// See the module docs.
pub fn install(ctx: &Ctx, r: &Resolved, opts: &InstallOpts) -> Result<ExecutorInstall, CasterError> {
    let env = &r.env;
    let aopts = AdapterOpts {
        guard_bin: opts.guard_bin.clone(),
        ..AdapterOpts::default()
    };
    // The guard binary is executor-visible too: a build whose paths name a leak term (a checkout under a
    // directory named after the primary, an unremapped debug build of the primary's repository) is refused.
    let guard_text = crate::adapters::guard_source(&aopts)
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let adapter = adapter_with(&r.kind, aopts).ok_or_else(|| {
        CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {}: unknown kind {}", env.name, r.kind),
        )
    })?;
    let tools = shim::plan(ctx, env)?;

    let spec = guard_spec(ctx, env);
    let policy_json = serde_json::to_string_pretty(&spec)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the guard policy does not serialise"))?
        + "\n";
    let gitconfig = gitconfig(env);
    let cli = resolve_cli(ctx, &r.kind, &env.cli);
    let launch = launcher(ctx, env, &cli, &tools)?;
    let block = match vendor_config(&r.kind, &env.home) {
        Some(config) => Some((config, crate::adapters::block_body(&r.kind, env)?)),
        None => None,
    };
    let mut texts: Vec<(String, String)> = vec![
        ("guard-policy.json".into(), policy_json.clone()),
        (".gitconfig".into(), gitconfig.clone()),
        (launcher_name().into(), launch.clone()),
    ];
    if let Some((_, body)) = &block {
        texts.push(("the vendor block".into(), body.clone()));
    }
    if let Some(text) = guard_text {
        texts.push(("the guard binary".into(), text));
    }
    let leaks: Vec<String> = texts
        .iter()
        .flat_map(|(what, text)| leak::scan(ctx, env, what, text))
        .map(|f| match f.line {
            Some(n) => format!("{} (line {n})", f.message),
            None => f.message,
        })
        .collect();
    if !leaks.is_empty() {
        return Err(CasterError::new(
            ErrorCode::BriefLeak,
            format!(
                "executor {}: nothing was written, because a file would leak: {}",
                env.name,
                leaks.join("; ")
            ),
        ));
    }

    let journal = journal_dir(&env.home);
    let mut txn = Txn::begin(&journal, &format!("executor install {}", env.name))?;
    adapter.install(env, &executor_policy(ctx, env), &mut txn)?;
    txn.write(&policy_path(&env.home), policy_json.into_bytes(), WriteMode::Replace);
    txn.write(
        &user_dir(&env.home).join(".gitconfig"),
        gitconfig.into_bytes(),
        WriteMode::Replace,
    );
    let launcher_path = caster_dir(&env.home).join(launcher_name());
    txn.write_exec(&launcher_path, launch.into_bytes(), WriteMode::Replace);
    let mut plan = txn.try_plan()?;
    if let Some((config, body)) = &block {
        redact_vendor_diff(&mut plan, config, body);
    }

    let mut out = ExecutorInstall::default();
    out.name = env.name.clone();
    out.shim = tools.iter().map(|t| t.name.clone()).collect();
    out.notes = crate::adapters::guard_limits(&r.kind, &env.name);
    if ctx.plan_only() {
        out.plan = plan;
        return Ok(out);
    }
    let txn_id = txn.id().to_string();
    let result = txn.apply()?;
    if let Some((config, _)) = &block
        && !parses(config)
    {
        Txn::rollback(&journal, &txn_id)?;
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "{} did not parse after the guard block was merged; the original was restored",
                config.display()
            ),
        ));
    }
    for d in home_dirs(env) {
        std::fs::create_dir_all(&d)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot create {}: {}", d.display(), e.kind())))?;
    }
    let done: Vec<ShimTool> = shim::apply(&env.home, &tools)?;
    out.shim = done.iter().map(|t| t.name.clone()).collect();
    out.plan = plan;
    out.result = Some(result);
    Ok(out)
}

/// Shows the vendor config's step as the managed block's lines only. The plan is printed, and the context lines
/// of a diff of that file could quote a key it holds (R-CRED-01).
fn redact_vendor_diff(plan: &mut TxnPlan, config: &Path, body: &str) {
    let shown = config.to_string_lossy().replace('\\', "/");
    let block = managed_block("", BLOCK, "#", body);
    for s in plan.steps.iter_mut().filter(|s| Path::new(&s.path) == config) {
        let mut d = format!(
            "--- a/{shown}\n+++ b/{shown}\n@@ the managed block `# >>> caster {BLOCK}`; the file's own lines are not shown @@\n"
        );
        for l in block.lines() {
            d.push('+');
            d.push_str(l);
            d.push('\n');
        }
        s.diff = d;
    }
}

/// Whether a TOML file parses (a missing file counts as parsing).
fn parses(config: &Path) -> bool {
    match std::fs::read_to_string(config) {
        Ok(t) => toml::from_str::<toml::Table>(&t).is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_gitconfig_is_minimal_and_neutral() {
        let env = ExecEnv {
            name: "kimi".into(),
            clone: std::path::PathBuf::from(r"C:\work\acme-exec"),
            ..ExecEnv::default()
        };
        let text = gitconfig(&env);
        assert!(text.contains("\tname = kimi\n"));
        assert!(text.contains("\tautocrlf = false\n"));
        assert!(text.contains("[credential]\n\thelper =\n"));
        assert!(text.contains("\tdirectory = C:/work/acme-exec\n"));
        assert!(caster_formats::leak::scan(&text, &[]).is_empty());
    }

    #[test]
    fn install_parses_treats_a_missing_file_as_fine() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("config.toml");
        assert!(parses(&f));
        std::fs::write(&f, "a = 1\n").unwrap();
        assert!(parses(&f));
        std::fs::write(&f, "a = \n").unwrap();
        assert!(!parses(&f));
    }
}
