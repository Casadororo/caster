//! Plan mode (`--plan`): an op whose effect is not Read returns its plan and writes nothing (architecture §7.2).
//!
//! The op body checks `ctx.opts.plan` and returns its plan. The wrapper backs that up for the side effects that
//! go through providers: under `--plan` the op runs with a context whose plugin changes, session launches and
//! gate runs are refused, while plugin reads still answer.

use crate::ctx::Ctx;
use crate::providers::{GateRunner, PluginSource, SessionLauncher};
use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::flow::{AcceptanceResult, GateMode, GateRecord};
use caster_contracts::ids::SliceId;
use caster_contracts::session::{LaunchRequest, LaunchedSession};
use caster_contracts::{CasterError, ErrorCode};
use std::path::Path;
use std::sync::Arc;

/// The context an op runs with under `--plan`.
pub(crate) fn plan_ctx(ctx: &Ctx) -> Ctx {
    let mut c = ctx.clone();
    c.providers.plugins = Arc::new(PlanPlugins(ctx.providers.plugins.clone()));
    c.providers.launcher = Arc::new(PlanLauncher);
    c.providers.gate = Arc::new(PlanGate);
    c
}

fn refused(what: &str) -> CasterError {
    CasterError::new(
        ErrorCode::CapabilityDenied,
        format!("--plan: {what} does not run in plan mode"),
    )
}

struct PlanPlugins(Arc<dyn PluginSource>);

impl PluginSource for PlanPlugins {
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError> {
        self.0.installed()
    }

    fn marketplace_add(&self, _source: &str, _scope: Scope) -> Result<(), CasterError> {
        Err(refused("adding a plugin marketplace"))
    }

    fn marketplace_remove(&self, _name: &str) -> Result<(), CasterError> {
        Err(refused("removing a plugin marketplace"))
    }

    fn install(&self, _plugin: &str, _scope: Scope, _cwd: &Path) -> Result<(), CasterError> {
        Err(refused("installing a plugin"))
    }

    fn update(&self, _plugin: &str) -> Result<(), CasterError> {
        Err(refused("updating a plugin"))
    }

    fn uninstall(&self, _plugin: &str, _scope: Scope, _cwd: &Path) -> Result<(), CasterError> {
        Err(refused("uninstalling a plugin"))
    }

    fn validate(&self, dir: &Path) -> Result<Vec<String>, CasterError> {
        self.0.validate(dir)
    }
}

struct PlanLauncher;

impl SessionLauncher for PlanLauncher {
    fn up(&self, _req: &LaunchRequest) -> Result<LaunchedSession, CasterError> {
        Err(refused("launching a session"))
    }
}

struct PlanGate;

impl GateRunner for PlanGate {
    fn run(&self, _ctx: &Ctx, _dir: &Path, _mode: GateMode, _verify: &str) -> Result<GateRecord, CasterError> {
        Err(refused("the gate"))
    }

    fn accept(
        &self,
        _ctx: &Ctx,
        _id: &SliceId,
        _dir: &Path,
        _brief_commit: &str,
    ) -> Result<AcceptanceResult, CasterError> {
        Err(refused("the acceptance lines"))
    }
}
