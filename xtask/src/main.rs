//! xtask: codegen and checks for the caster workspace (architecture §7.16).
//!
//! Run as `cargo run -p xtask --locked -- <command>`. Every check prints one line per finding and a summary,
//! and exits 0 when clean, 1 on findings and 2 when it could not run.

mod app;
mod budgets;
mod capabilities;
mod check;
mod ci;
mod dist;
mod genericity;
mod guard_scan;
mod hooks_json;
mod install;
mod manifests;
mod real;
mod reference;
mod rules;
mod schemas;
mod screenshots;
mod stubs;
mod tsgen;
mod util;
mod workspace;

use clap::{Parser, Subcommand};
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(name = "xtask", about = "Codegen and checks for the caster workspace")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Scan the tree, or the staged blobs, for denied origin-specific terms (architecture §18).
    Genericity(genericity::GenericityArgs),
    /// Write the JSON Schemas of every data contract to schemas/v1/ (`--check` for drift).
    Schemas(schemas::SchemasArgs),
    /// Keep crate, plugin and marketplace versions in sync (`--check` to only compare).
    Manifests(manifests::ManifestsArgs),
    /// Check rules.toml against the tests, the chapters and the policy rule IDs; regenerate chapter 14's table.
    Rules(rules::RulesArgs),
    /// Check the skill listing and MCP token budgets.
    Budgets(budgets::BudgetsArgs),
    /// Generate the reference docs by running the built `caster` binary (`--check` for drift).
    Reference(reference::ReferenceArgs),
    /// Check the capability rules of architecture §2.
    Capabilities(capabilities::CapabilitiesArgs),
    /// Build the release guard alone and scan it for leak terms; check the release caster for the canary marker.
    GuardScan(guard_scan::GuardScanArgs),
    /// Check plugin/hooks/hooks.json.
    HooksJson(hooks_json::HooksJsonArgs),
    /// Report the `todo!` stubs left.
    Stubs(stubs::StubsArgs),
    /// Run every check.
    Check(check::CheckArgs),
    /// Run the whole local CI (the repository has no hosted CI): lint, build, tests, checks, scans and docs.
    Ci(ci::CiArgs),
    /// Build the release binaries on this machine, scan them, and write them with SHA-256 sums to build/dist.
    Dist(dist::DistArgs),
    /// Verify the live facts against a real Claude Code (local only, with the owner's go).
    Real(real::RealArgs),
    /// The hook side of `real`: records one hook input.
    #[command(hide = true)]
    RealProbe(real::ProbeArgs),
    /// Install `caster`, `caster-cockpit` and `caster-engine`, then `caster-guard` in its own invocation.
    Install(install::InstallArgs),
    /// Draw the README's images in docs/assets/ from the real cockpit and CLI (`--check` for drift).
    Screenshots(screenshots::ScreenshotsArgs),
    /// The desktop app: build it, generate its TypeScript (`gen --check` for drift), run it (docs/design/app.md §5.4).
    App(app::AppArgs),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match &cli.command {
        Cmd::Genericity(args) => genericity::run(args),
        Cmd::Schemas(args) => schemas::run(args),
        Cmd::Manifests(args) => manifests::run(args),
        Cmd::Rules(args) => rules::run(args),
        Cmd::Budgets(args) => budgets::run(args),
        Cmd::Reference(args) => reference::run(args),
        Cmd::Capabilities(args) => capabilities::run(args),
        Cmd::GuardScan(args) => guard_scan::run(args),
        Cmd::HooksJson(args) => hooks_json::run(args),
        Cmd::Stubs(args) => stubs::run(args),
        Cmd::Check(args) => check::run(args),
        Cmd::Ci(args) => ci::run(args),
        Cmd::Dist(args) => dist::run(args),
        Cmd::Real(args) => real::run(args),
        Cmd::RealProbe(args) => real::probe(args),
        Cmd::Install(args) => install::run(args),
        Cmd::Screenshots(args) => screenshots::run(args),
        Cmd::App(args) => app::run(args),
    }
}
