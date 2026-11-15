//! caster-cockpit: the owner's terminal view of a caster project, centred on its orchestrator session (what it
//! says, what it needs), with the slice pipeline, the quota windows and the owner's open questions; the
//! orchestrator opens embedded. Launched as `caster cockpit [args]`. Read-only toward every source: the project
//! state comes from caster-state, the sessions from caster-claude, the configuration from caster's own files. The
//! only things it writes are the owner's own: a hold from the `H` key (provenance `cockpit_key`), and the user
//! config when `--migrate-config` converts the old cockpit config.

mod cells;
mod collect;
mod config;
mod demo;
mod derive;
mod legacy;
mod model;
mod owner;
mod report;
mod ui;

use config::{Config, Target};
use std::path::PathBuf;

const HELP: &str = "caster-cockpit - the owner's view of a caster project

usage:
  caster cockpit [options]            open the cockpit
  caster cockpit --print              print one snapshot as text and exit (quotas read when their cache is old)
  caster cockpit --json               print one caster.status/1 snapshot as JSON and exit
  caster cockpit --frame [W H]        draw the main states once at W x H (default 160 x 45) as plain text
  caster cockpit --demo [W H] [--cells]
                                      the same for a built-in demo project (the README's screenshots); --cells
                                      prints each state's styled cells as JSON instead of plain text
  caster cockpit --config             print where the settings come from, and the keys the cockpit reads
  caster cockpit --migrate-config [FILE] [--dry-run]
                                      convert the old cockpit config (default <config_dir>/cockpit/config.toml):
                                      its machine facts go to the user config, and the project keys to add to
                                      caster.toml are printed; --dry-run writes nothing
  caster cockpit --help

options:
  -C <dir>                            run as if started in <dir>
  --project <id>                      the project the user config lists under [projects.<id>]
  --user-config <file>                the user config file (else CASTER_CONFIG, else the default location)

Outside a project, the cockpit opens the one project the user config lists. While no user config exists, the old
cockpit config is read as a fallback.";

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Run,
    Help,
    Print,
    Json,
    Config,
    Frame(u16, u16),
    /// The built-in demo project; `true` prints styled cells as JSON.
    Demo(u16, u16, bool),
    Migrate(legacy::MigrateOpts),
}

/// Reads the arguments: the mode and the project target.
fn parse(args: &[String]) -> anyhow::Result<(Mode, Target)> {
    let mut mode = Mode::Run;
    let mut target = Target::default();
    let mut dry_run = false;
    let mut cells = false;
    let mut it = args.iter().peekable();
    let set = |mode: &mut Mode, m: Mode| -> anyhow::Result<()> {
        if *mode != Mode::Run {
            anyhow::bail!("one mode at a time\n\n{HELP}");
        }
        *mode = m;
        Ok(())
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => set(&mut mode, Mode::Help)?,
            "--print" => set(&mut mode, Mode::Print)?,
            "--json" => set(&mut mode, Mode::Json)?,
            "--config" => set(&mut mode, Mode::Config)?,
            "--frame" | "--demo" => {
                let mut size = |default: u16| match it.peek().and_then(|s| s.parse::<u16>().ok()) {
                    Some(n) => {
                        it.next();
                        n
                    }
                    None => default,
                };
                let w = size(160);
                let h = size(45);
                let m = if a == "--demo" {
                    Mode::Demo(w, h, false)
                } else {
                    Mode::Frame(w, h)
                };
                set(&mut mode, m)?;
            }
            "--cells" => cells = true,
            "--migrate-config" => {
                let mut o = legacy::MigrateOpts::default();
                if let Some(f) = it.next_if(|f| !f.starts_with('-')) {
                    o.file = Some(PathBuf::from(f));
                }
                set(&mut mode, Mode::Migrate(o))?;
            }
            "--dry-run" => dry_run = true,
            "-C" | "--project-dir" => {
                let dir = it.next().ok_or_else(|| anyhow::anyhow!("{a} needs a directory"))?;
                target.dir = Some(PathBuf::from(dir));
            }
            "--project" => {
                let id = it
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--project needs a project ID"))?;
                target.project = Some(id.clone());
            }
            "--user-config" => {
                let f = it.next().ok_or_else(|| anyhow::anyhow!("--user-config needs a file"))?;
                target.user_config = Some(PathBuf::from(f));
            }
            other => anyhow::bail!("unknown argument {other}\n\n{HELP}"),
        }
    }
    match &mut mode {
        Mode::Migrate(o) => {
            o.dry_run = dry_run;
            o.project = target.project.clone();
        }
        Mode::Demo(_, _, c) => *c = cells,
        _ if cells => anyhow::bail!("--cells goes with --demo\n\n{HELP}"),
        _ if dry_run => anyhow::bail!("--dry-run goes with --migrate-config\n\n{HELP}"),
        _ => {}
    }
    Ok((mode, target))
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mode, target) = parse(&args)?;
    match &mode {
        Mode::Help => {
            println!("{HELP}");
            return Ok(());
        }
        Mode::Demo(w, h, cells) => {
            // The demo needs no project: it is built in memory and drawn by the real views.
            let cfg = demo::config();
            let snap = demo::snapshot(&cfg);
            if *cells {
                let docs: Vec<serde_json::Value> = ui::states(cfg, snap, *w, *h)?
                    .iter()
                    .map(|(name, buf)| cells::to_json(name, buf))
                    .collect();
                println!("{}", serde_json::to_string(&docs)?);
            } else {
                print!("{}", ui::frames(cfg, snap, *w, *h)?);
            }
            return Ok(());
        }
        Mode::Migrate(o) => {
            // A migration needs no project: it may run before the repository has a caster.toml.
            let mut opts = caster_op::GlobalOpts::default();
            opts.project = target.dir.clone();
            opts.config = target.user_config.clone();
            let ctx = caster::context(&opts).map_err(|e| anyhow::anyhow!("{}", e.message))?;
            print!("{}", legacy::migrate(&ctx, o)?);
            return Ok(());
        }
        _ => {}
    }
    let ctx = config::context(&target)?;
    let mut cfg = Config::from_ctx(&ctx);
    cfg.notice = config::legacy_notice(&ctx);
    match mode {
        Mode::Config => {
            print!("{}", config::describe(&ctx));
            Ok(())
        }
        Mode::Print => {
            let snap = collect::snapshot_once(&ctx, &cfg);
            if let Some(n) = &cfg.notice {
                println!("{n}");
            }
            print!("{}", report::render(&snap, &cfg));
            Ok(())
        }
        Mode::Json => match collect::status_json(&ctx) {
            Ok(text) => {
                println!("{text}");
                Ok(())
            }
            Err(e) => {
                eprintln!("caster cockpit: {:?}: {}", e.code, e.message);
                std::process::exit(i32::from(e.code.exit_code()));
            }
        },
        Mode::Frame(w, h) => {
            let snap = collect::snapshot_once(&ctx, &cfg);
            print!("{}", ui::frames(cfg, snap, w, h)?);
            Ok(())
        }
        Mode::Run | Mode::Help | Mode::Demo(..) | Mode::Migrate(_) => ui::run(config::factory(target, ctx), cfg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| (*a).to_string()).collect()
    }

    #[test]
    fn cockpit_arguments_parse() {
        assert_eq!(parse(&args(&[])).unwrap().0, Mode::Run);
        assert_eq!(parse(&args(&["--frame"])).unwrap().0, Mode::Frame(160, 45));
        assert_eq!(parse(&args(&["--frame", "120", "36"])).unwrap().0, Mode::Frame(120, 36));
        assert_eq!(
            parse(&args(&["--demo", "120", "36", "--cells"])).unwrap().0,
            Mode::Demo(120, 36, true)
        );
        assert_eq!(parse(&args(&["--demo"])).unwrap().0, Mode::Demo(160, 45, false));
        assert!(
            parse(&args(&["--frame", "--cells"])).is_err(),
            "--cells only with --demo"
        );
        let (m, t) = parse(&args(&["--print", "-C", "repo", "--project", "acme"])).unwrap();
        assert_eq!(m, Mode::Print);
        assert_eq!(t.dir, Some(PathBuf::from("repo")));
        assert_eq!(t.project.as_deref(), Some("acme"));
        assert!(parse(&args(&["--print", "--json"])).is_err(), "one mode at a time");
        assert!(parse(&args(&["--nope"])).is_err());
        assert!(parse(&args(&["-C"])).is_err());
        let (m, _) = parse(&args(&[
            "--migrate-config",
            "old.toml",
            "--dry-run",
            "--project",
            "acme",
        ]))
        .unwrap();
        let o = legacy::MigrateOpts {
            file: Some(PathBuf::from("old.toml")),
            dry_run: true,
            project: Some("acme".into()),
        };
        assert_eq!(m, Mode::Migrate(o));
        let (m, _) = parse(&args(&["--migrate-config", "--dry-run"])).unwrap();
        assert!(
            matches!(&m, Mode::Migrate(o) if o.file.is_none() && o.dry_run),
            "the default old file: {m:?}"
        );
        assert!(
            parse(&args(&["--dry-run"])).is_err(),
            "--dry-run only with --migrate-config"
        );
    }
}
