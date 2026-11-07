//! `xtask check`: every repository check in one run (architecture §7.16, §18): schemas, manifests, rules,
//! budgets, capabilities, genericity, hooks-json and stubs, each in its check mode. Every check runs even when
//! an earlier one fails; the exit code is 0 only when all pass. `guard-scan` and `reference --check` build
//! release or full binaries and run as their own CI steps.

use crate::util::{cargo, output, root_or_default};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct CheckArgs {
    /// Collect test names for `rules` by scanning the sources instead of listing them with cargo.
    #[arg(long)]
    pub scan_tests: bool,
    /// Do not build the caster binary for the MCP budgets (they are then skipped when it is not built).
    #[arg(long)]
    pub no_build: bool,
    /// Skip the stub count (during the build waves, stubs of later slices are expected).
    #[arg(long)]
    pub allow_stubs: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// One check of the run.
struct Step {
    name: &'static str,
    run: Box<dyn Fn() -> ExitCode>,
}

fn steps(root: &Path, args: &CheckArgs) -> Vec<Step> {
    let r = Some(root.to_path_buf());
    let schemas = crate::schemas::SchemasArgs {
        check: true,
        root: r.clone(),
    };
    let manifests = crate::manifests::ManifestsArgs {
        check: true,
        root: r.clone(),
    };
    let rules = crate::rules::RulesArgs {
        check: true,
        scan: args.scan_tests,
        root: r.clone(),
        ..Default::default()
    };
    let caster = crate::util::workspace_bin(root, "caster");
    let budgets = crate::budgets::BudgetsArgs {
        skills_only: caster.is_none(),
        caster,
        root: r.clone(),
        ..Default::default()
    };
    let capabilities = crate::capabilities::CapabilitiesArgs { root: r.clone() };
    let genericity = crate::genericity::GenericityArgs {
        root: r.clone(),
        ..Default::default()
    };
    let hooks = crate::hooks_json::HooksJsonArgs {
        root: r.clone(),
        ..Default::default()
    };
    let stubs = crate::stubs::StubsArgs {
        summary: true,
        root: r,
        ..Default::default()
    };
    let mut v = vec![
        Step {
            name: "schemas",
            run: Box::new(move || crate::schemas::run(&schemas)),
        },
        Step {
            name: "manifests",
            run: Box::new(move || crate::manifests::run(&manifests)),
        },
        Step {
            name: "rules",
            run: Box::new(move || crate::rules::run(&rules)),
        },
        Step {
            name: "budgets",
            run: Box::new(move || crate::budgets::run(&budgets)),
        },
        Step {
            name: "capabilities",
            run: Box::new(move || crate::capabilities::run(&capabilities)),
        },
        Step {
            name: "genericity",
            run: Box::new(move || crate::genericity::run(&genericity)),
        },
        Step {
            name: "hooks-json",
            run: Box::new(move || crate::hooks_json::run(&hooks)),
        },
    ];
    if !args.allow_stubs {
        v.push(Step {
            name: "stubs",
            run: Box::new(move || crate::stubs::run(&stubs)),
        });
    }
    v
}

pub fn run(args: &CheckArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    if !args.no_build {
        let mut cmd = cargo();
        cmd.current_dir(&root)
            .args(["build", "-p", "caster", "--bins", "--locked"]);
        if let Err(e) = output(&mut cmd, "cargo build -p caster --bins") {
            eprintln!("check: the caster binary does not build; MCP budgets are skipped: {e:#}");
        }
    }
    let mut failed = Vec::new();
    for step in steps(&root, args) {
        println!("== {}", step.name);
        if (step.run)() != ExitCode::SUCCESS {
            failed.push(step.name);
        }
    }
    if failed.is_empty() {
        println!("check: all passed");
        ExitCode::SUCCESS
    } else {
        println!("check: failed: {}", failed.join(", "));
        ExitCode::from(crate::util::EXIT_FINDINGS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_runs_every_check_in_order() {
        let root = crate::util::workspace_root();
        let names: Vec<&str> = steps(&root, &CheckArgs::default()).iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "schemas",
                "manifests",
                "rules",
                "budgets",
                "capabilities",
                "genericity",
                "hooks-json",
                "stubs"
            ]
        );
        let without_stubs = CheckArgs {
            allow_stubs: true,
            ..CheckArgs::default()
        };
        assert!(!steps(&root, &without_stubs).iter().any(|s| s.name == "stubs"));
    }
}
