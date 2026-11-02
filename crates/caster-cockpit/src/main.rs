//! waggle: a terminal view of an agent-run project, centred on its orchestrator session (what it says, what it needs),
//! with the slice pipeline, both vendors' limits and the owner's open questions; the orchestrator opens embedded.
//! Read-only toward every source.

mod collect;
mod config;
mod derive;
mod limits;
mod model;
mod report;
mod sources;
mod ui;

use config::Config;

const HELP: &str = "waggle - see the hive

usage:
  waggle                 open the dashboard
  waggle --print         print one snapshot as text and exit (quotas fetched once)
  waggle --json          print one snapshot as JSON and exit (no tokens in it, only what the views show)
  waggle --frame [W H]   draw the main states once at W x H (default 160 x 45) as plain text
  waggle --init-config   write the config template to %APPDATA%\\waggle\\config.toml
  waggle --help";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some("--init-config") => {
            let p = Config::path().ok_or_else(|| anyhow::anyhow!("no config dir"))?;
            if p.exists() {
                anyhow::bail!("{} exists; edit it instead", p.display());
            }
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(&p, config::TEMPLATE)?;
            println!("wrote {}", p.display());
            Ok(())
        }
        Some("--print") => {
            let cfg = Config::load()?;
            print!(
                "{}",
                report::render(&snapshot_once(&cfg), &cfg.project, cfg.window_budget)
            );
            Ok(())
        }
        Some("--json") => {
            let cfg = Config::load()?;
            println!("{}", serde_json::to_string_pretty(&snapshot_once(&cfg))?);
            Ok(())
        }
        Some("--frame") => {
            let cfg = Config::load()?;
            let w = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(160);
            let h = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(45);
            let snap = snapshot_once(&cfg);
            print!("{}", ui::frames(cfg, snap, w, h)?);
            Ok(())
        }
        Some(other) => anyhow::bail!("unknown argument {other}\n\n{HELP}"),
        None => ui::run(Config::load()?),
    }
}

/// One snapshot with fresh quotas (blocking), for the non-interactive modes.
fn snapshot_once(cfg: &Config) -> model::Snapshot {
    let quotas = std::sync::Mutex::new(collect::Quotas::default());
    collect::Collector::fetch_quotas(cfg, &quotas);
    let mut snap = collect::Collector::new(cfg.clone()).snapshot();
    if let Ok(q) = quotas.lock() {
        snap.claude = q.claude.clone();
        snap.kimi = q.kimi.clone();
    }
    snap
}
