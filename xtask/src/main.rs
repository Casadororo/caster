//! xtask: codegen and checks for the caster workspace (architecture §7.16).
//!
//! Run as `cargo run -p xtask --locked -- <command>`. The bootstrap builds `genericity`; slice F6 builds the
//! other commands, which print "not built yet" and exit 1 until then.

mod genericity;

use clap::{Parser, Subcommand};
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(name = "xtask", about = "Codegen and checks for the caster workspace")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

/// Arguments of a command that is not built yet, accepted as given.
#[derive(Debug, Clone, Default, clap::Args)]
struct Pending {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
    args: Vec<String>,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Scan the tree, or the staged blobs, for denied origin-specific terms (architecture §18).
    Genericity(genericity::GenericityArgs),
    /// Write the JSON Schemas of every data contract to schemas/v1/ (`--check` for drift).
    Schemas(Pending),
    /// Keep crate, plugin and marketplace versions in sync.
    Manifests(Pending),
    /// Check rules.toml against the tests, the chapters and the policy rule IDs.
    Rules(Pending),
    /// Check the skill listing and MCP token budgets.
    Budgets(Pending),
    /// Generate the reference docs by running the built `caster` binary.
    Reference(Pending),
    /// Check the capability rules of architecture §2.
    Capabilities(Pending),
    /// Scan the release guard binary for leak terms.
    GuardScan(Pending),
    /// Check plugin/hooks/hooks.json.
    HooksJson(Pending),
    /// Report the `todo!` stubs left.
    Stubs(Pending),
    /// Run every check.
    Check(Pending),
    /// Verify the live facts against a real Claude Code (local only, with the owner's go).
    Real(Pending),
    /// Install `caster` and `caster-cockpit`.
    Install(Pending),
}

impl Cmd {
    fn name(&self) -> &'static str {
        match self {
            Cmd::Genericity(_) => "genericity",
            Cmd::Schemas(_) => "schemas",
            Cmd::Manifests(_) => "manifests",
            Cmd::Rules(_) => "rules",
            Cmd::Budgets(_) => "budgets",
            Cmd::Reference(_) => "reference",
            Cmd::Capabilities(_) => "capabilities",
            Cmd::GuardScan(_) => "guard-scan",
            Cmd::HooksJson(_) => "hooks-json",
            Cmd::Stubs(_) => "stubs",
            Cmd::Check(_) => "check",
            Cmd::Real(_) => "real",
            Cmd::Install(_) => "install",
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match &cli.command {
        Cmd::Genericity(args) => genericity::run(args),
        other => {
            eprintln!("xtask {}: not built yet", other.name());
            ExitCode::from(1)
        }
    }
}
