//! The ops of this crate (architecture §8.2): doctor, config, schema, report and version.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). Every op reads, except
//! `config migrate`, which rewrites `caster.toml` as one transaction (`--plan` previews it). `schema dump` and
//! `report` write only the files the caller names (or, for `report`, a file in the ops dir).

use crate::{config_ops, site};
use caster_contracts::adopt::{CheckResult, CheckStatus, DoctorReport};
use caster_contracts::config::{ConfigFile, FindingLevel, KeyDoc};
use caster_contracts::input::{
    ConfigExplainInput, ConfigGetInput, ConfigMigrateInput, ConfigPathsInput, ConfigShowInput, ConfigValidateInput,
    DoctorInput, ReportInput, SchemaDumpInput, SchemaListInput, SchemaShowInput, VersionInput,
};
use caster_contracts::meta::{
    ConfigGet, ConfigMigrate, ConfigPaths, ConfigShow, ConfigValidate, ReportOutput, SchemaDump, SchemaList,
    SchemaShow, VersionOutput,
};
use caster_contracts::rules::Strength;
use caster_contracts::{CasterError, ENVELOPE, ErrorCode};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};
use serde::Serialize;
use serde_json::Value;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

// ---------------------------------------------------------------------------------------------------------------
// doctor

/// The checks named by `--check` (IDs or family names, comma-separated or repeated); every check without one.
fn selected<'a>(ctx: &'a Ctx, filters: &[String]) -> Result<Vec<&'a dyn caster_op::DoctorCheck>, CasterError> {
    let wanted: Vec<String> = filters
        .iter()
        .flat_map(|f| f.split(','))
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    for w in &wanted {
        if !ctx.checks.iter().any(|c| c.id() == w || c.family() == w) {
            let mut families: Vec<&str> = ctx.checks.iter().map(|c| c.family()).collect();
            families.dedup();
            return Err(site::usage(format!(
                "no doctor check or family named {w}; families: {}",
                families.join(", ")
            )));
        }
    }
    Ok(ctx
        .checks
        .iter()
        .filter(|c| wanted.is_empty() || wanted.iter().any(|w| w == c.id() || w == c.family()))
        .map(|c| c.as_ref())
        .collect())
}

/// Runs the checks `filters` select, each isolated: a check that panics fails with a fixed message instead of
/// taking the report down. `ok` is false when any check fails.
pub(crate) fn run_checks(ctx: &Ctx, filters: &[String]) -> Result<DoctorReport, CasterError> {
    let mut report = DoctorReport::default();
    for check in selected(ctx, filters)? {
        let mut r = catch_unwind(AssertUnwindSafe(|| check.run(ctx))).unwrap_or_else(|_| {
            let mut r = CheckResult::new(check.id(), check.family(), CheckStatus::Fail, "the check panicked");
            r.fix = Some("report it with caster report --out caster-report.md".into());
            r
        });
        if r.id.is_empty() {
            r.id = check.id().to_string();
        }
        if r.family.is_empty() {
            r.family = check.family().to_string();
        }
        report.checks.push(r);
    }
    report.ok = !report.checks.iter().any(|c| c.status == CheckStatus::Fail);
    Ok(report)
}

/// The fix commands of the failing checks, then of the warnings, each once, in check order.
fn fix_plan(checks: &[CheckResult]) -> Vec<String> {
    let mut plan: Vec<String> = Vec::new();
    for status in [CheckStatus::Fail, CheckStatus::Warn] {
        for fix in checks
            .iter()
            .filter(|c| c.status == status)
            .filter_map(|c| c.fix.as_ref())
        {
            if !plan.contains(fix) {
                plan.push(fix.clone());
            }
        }
    }
    plan
}

/// `caster doctor` (reads): run the doctor checks, with evidence and fix commands.
pub struct DoctorOp;

impl Op for DoctorOp {
    const NAME: &'static str = "doctor";
    const CLI: &'static [&'static str] = &["doctor"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Run the doctor checks, with evidence and fix commands";
    const DATA_CONTRACT: &'static str = "caster.doctor/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("doctor", McpFamily::Admin, McpMeta::ORCHESTRATOR_ROLES));
    type Input = DoctorInput;
    type Output = Out<DoctorReport>;

    /// With `--rules` alone, only the rules; otherwise the selected checks (all without `--check`), and the fix
    /// plan with `--fix-plan`.
    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let mut report = if input.rules && input.checks.is_empty() {
            let mut r = DoctorReport::default();
            r.ok = true;
            r
        } else {
            run_checks(ctx, &input.checks)?
        };
        if input.rules {
            report.rules = crate::checks::rule_statuses(ctx);
        }
        if input.fix_plan {
            report.fix_plan = fix_plan(&report.checks);
        }
        Ok(report.into())
    }
}

fn tag(s: CheckStatus) -> &'static str {
    match s {
        CheckStatus::Pass => "pass",
        CheckStatus::Skip => "skip",
        CheckStatus::Warn => "WARN",
        _ => "FAIL",
    }
}

fn strength(s: Strength) -> &'static str {
    match s {
        Strength::Hard => "hard",
        Strength::Soft => "soft",
        _ => "discipline",
    }
}

/// A report of at most this many checks (a `--check` selection) shows the passing ones in full too.
const DETAIL_MAX: usize = 5;

/// The text form of a doctor report: each finding with its evidence and fix, the passing checks on one line (in
/// full for a short selection), and a summary.
pub(crate) fn doctor_text(r: &DoctorReport, out: &mut String, opts: &RenderOpts) {
    let detail = r.checks.len() <= DETAIL_MAX && !opts.quiet;
    if !r.rules.is_empty() {
        let live = r.rules.iter().filter(|x| x.live).count();
        let _ = writeln!(out, "Rules ({live} of {} live):", r.rules.len());
        for x in &r.rules {
            let _ = writeln!(
                out,
                "  {:<11} {:<10} {:<8} {}",
                x.id,
                strength(x.strength),
                if x.live { "live" } else { "not live" },
                x.enforced_by.join(", ")
            );
        }
    }
    let mut passed = Vec::new();
    let mut counts = [0usize; 4];
    for c in &r.checks {
        match c.status {
            CheckStatus::Pass if detail => counts[0] += 1,
            CheckStatus::Pass => {
                counts[0] += 1;
                passed.push(c.id.as_str());
                continue;
            }
            CheckStatus::Skip => {
                counts[3] += 1;
                if !opts.quiet {
                    let _ = writeln!(out, "skip {:<7} {}", c.id, c.message);
                }
                continue;
            }
            CheckStatus::Warn => counts[1] += 1,
            _ => counts[2] += 1,
        }
        let _ = writeln!(out, "{} {:<7} {}", tag(c.status), c.id, c.message);
        for e in &c.evidence {
            let _ = writeln!(out, "             {e}");
        }
        if let Some(f) = &c.fix {
            let _ = writeln!(out, "             fix: {f}");
        }
    }
    if !passed.is_empty() && !opts.quiet {
        let _ = writeln!(out, "pass {}", passed.join(" "));
    }
    if !r.checks.is_empty() {
        let _ = writeln!(
            out,
            "doctor: {}: {} passed, {} warnings, {} failures, {} skipped",
            if r.ok { "ok" } else { "findings" },
            counts[0],
            counts[1],
            counts[2],
            counts[3]
        );
    }
    if !r.fix_plan.is_empty() {
        out.push_str("Fix plan:\n");
        for (i, f) in r.fix_plan.iter().enumerate() {
            let _ = writeln!(out, "  {}. {f}", i + 1);
        }
    }
}

impl RenderText for Out<DoctorReport> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        doctor_text(&self.0, out, opts);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// config

/// `caster config show` (reads): show the project and user config.
pub struct ConfigShowOp;

impl Op for ConfigShowOp {
    const NAME: &'static str = "config.show";
    const CLI: &'static [&'static str] = &["config", "show"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show the project and user config";
    const DATA_CONTRACT: &'static str = "caster.config.show/1";
    type Input = ConfigShowInput;
    type Output = Out<ConfigShow>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        config_ops::show(ctx, input.effective).map(Into::into)
    }
}

/// `caster config get` (reads): print one config value by its dotted key.
pub struct ConfigGetOp;

impl Op for ConfigGetOp {
    const NAME: &'static str = "config.get";
    const CLI: &'static [&'static str] = &["config", "get"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Print one config value by its dotted key";
    const DATA_CONTRACT: &'static str = "caster.config.get/1";
    type Input = ConfigGetInput;
    type Output = Out<ConfigGet>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        config_ops::get(ctx, &input.key).map(Into::into)
    }
}

/// `caster config validate` (reads): validate the config files and their scopes.
pub struct ConfigValidateOp;

impl Op for ConfigValidateOp {
    const NAME: &'static str = "config.validate";
    const CLI: &'static [&'static str] = &["config", "validate"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Validate the config files and their scopes";
    const DATA_CONTRACT: &'static str = "caster.config.validate/1";
    type Input = ConfigValidateInput;
    type Output = Out<ConfigValidate>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        Ok(config_ops::validate(ctx).into())
    }
}

/// `caster config paths` (reads): show where caster reads and writes.
pub struct ConfigPathsOp;

impl Op for ConfigPathsOp {
    const NAME: &'static str = "config.paths";
    const CLI: &'static [&'static str] = &["config", "paths"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Show where caster reads and writes";
    const DATA_CONTRACT: &'static str = "caster.config.paths/1";
    type Input = ConfigPathsInput;
    type Output = Out<ConfigPaths>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        Ok(config_ops::paths(ctx).into())
    }
}

/// `caster config explain` (reads): explain a config key: its file, default and meaning.
pub struct ConfigExplainOp;

impl Op for ConfigExplainOp {
    const NAME: &'static str = "config.explain";
    const CLI: &'static [&'static str] = &["config", "explain"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Explain a config key: its file, default and meaning";
    const DATA_CONTRACT: &'static str = "caster.config.explain/1";
    type Input = ConfigExplainInput;
    type Output = Out<KeyDoc>;

    fn run(_ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        config_ops::explain(&input.key).map(Into::into)
    }
}

/// `caster config migrate` (writes the repository): migrate caster.toml to the current schema.
pub struct ConfigMigrateOp;

impl Op for ConfigMigrateOp {
    const NAME: &'static str = "config.migrate";
    const CLI: &'static [&'static str] = &["config", "migrate"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Migrate caster.toml to the current schema";
    const DATA_CONTRACT: &'static str = "caster.config.migrate/1";
    type Input = ConfigMigrateInput;
    type Output = Out<ConfigMigrate>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        config_ops::migrate(ctx).map(Into::into)
    }
}

/// A file label: `caster.toml` or the user config.
fn file_label(f: ConfigFile) -> &'static str {
    match f {
        ConfigFile::User => "the user config, <config_dir>/caster/config.toml",
        _ => "caster.toml",
    }
}

/// A value as TOML text, or as JSON when TOML cannot hold it.
fn as_toml<T: Serialize>(v: &T) -> String {
    toml::to_string_pretty(v)
        .or_else(|_| serde_json::to_string_pretty(v))
        .unwrap_or_default()
}

impl RenderText for Out<ConfigShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let s = &self.0;
        let effective = if s.effective { ", effective" } else { "" };
        match &s.project {
            Some(p) => {
                let _ = writeln!(
                    out,
                    "# caster.toml ({}{effective})\n{}",
                    s.project_file.as_deref().unwrap_or("not found"),
                    as_toml(p).trim_end()
                );
            }
            None => out.push_str("# caster.toml: none here\n"),
        }
        let _ = writeln!(
            out,
            "\n# user config ({}{effective})\n{}",
            s.user_file.as_deref().unwrap_or("defaults"),
            as_toml(&s.user).trim_end()
        );
    }
}

/// A JSON value in one line: a string as itself, anything else as JSON.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

impl RenderText for Out<ConfigGet> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if opts.quiet {
            let _ = writeln!(out, "{}", plain(&self.0.value));
        } else {
            let _ = writeln!(out, "{}  ({})", plain(&self.0.value), self.0.source);
        }
    }
}

fn level(l: FindingLevel) -> &'static str {
    match l {
        FindingLevel::Error => "error",
        FindingLevel::Warn => "warn",
        _ => "info",
    }
}

impl RenderText for Out<ConfigValidate> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let v = &self.0;
        for f in &v.findings {
            let key = if f.key.is_empty() {
                String::new()
            } else {
                format!(" {}", f.key)
            };
            let _ = writeln!(out, "{:<5} {}{key}: {}", level(f.level), f.id, f.message);
        }
        let errors = v.findings.iter().filter(|f| f.level == FindingLevel::Error).count();
        let warns = v.findings.iter().filter(|f| f.level == FindingLevel::Warn).count();
        if v.ok && warns == 0 {
            out.push_str("config: ok\n");
        } else {
            let _ = writeln!(
                out,
                "config: {}: {errors} errors, {warns} warnings",
                if v.ok { "ok" } else { "findings" }
            );
        }
    }
}

impl RenderText for Out<ConfigPaths> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let p = &self.0;
        for (k, v) in [
            ("root", &p.root),
            ("main root", &p.main_root),
            ("project file", &p.project_file),
            ("user file", &p.user_file),
            ("ops dir", &p.ops_dir),
            ("data dir", &p.data_dir),
            ("hooks dir", &p.hooks_dir),
        ] {
            if let Some(v) = v {
                let _ = writeln!(out, "{k:<13} {v}");
            }
        }
    }
}

impl RenderText for Out<KeyDoc> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let d = &self.0;
        let _ = writeln!(out, "{}  (in {})", d.key, file_label(d.file));
        let _ = writeln!(
            out,
            "default: {}",
            serde_json::to_string(&d.default).unwrap_or_default()
        );
        if !d.doc.is_empty() {
            let _ = writeln!(out, "{}", d.doc);
        }
    }
}

impl RenderText for Out<ConfigMigrate> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let m = &self.0;
        if m.plan.steps.is_empty() {
            let _ = writeln!(out, "caster.toml is at schema {}: nothing to migrate", m.to_schema);
            return;
        }
        let _ = writeln!(out, "caster.toml: schema {} -> {}", m.from_schema, m.to_schema);
        for s in &m.plan.steps {
            out.push_str(&s.diff);
            if !s.diff.ends_with('\n') {
                out.push('\n');
            }
        }
        match &m.result {
            Some(r) => {
                let _ = writeln!(out, "applied as transaction {} (undo: caster rollback {})", r.id, r.id);
            }
            None => out.push_str("plan only: nothing written\n"),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// schema

/// `caster schema list` (reads): list the data contracts.
pub struct SchemaListOp;

impl Op for SchemaListOp {
    const NAME: &'static str = "schema.list";
    const CLI: &'static [&'static str] = &["schema", "list"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the data contracts";
    const DATA_CONTRACT: &'static str = "caster.schema.list/1";
    type Input = SchemaListInput;
    type Output = Out<SchemaList>;

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        let mut out = SchemaList::default();
        out.contracts = caster_contracts::schema::CATALOG
            .iter()
            .map(|(n, _)| (*n).to_string())
            .collect();
        Ok(out.into())
    }
}

/// The contract a name means: exact, or the one contract with that name at any major (`caster.status.card`).
fn find_contract(name: &str) -> Result<&'static str, CasterError> {
    let name = name.trim();
    let catalog = caster_contracts::schema::CATALOG;
    if let Some((n, _)) = catalog.iter().find(|(n, _)| *n == name) {
        return Ok(n);
    }
    let by_name: Vec<&'static str> = catalog
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| n.rsplit_once('/').is_some_and(|(base, _)| base == name))
        .collect();
    match by_name.as_slice() {
        [one] => Ok(one),
        _ => Err(
            CasterError::new(ErrorCode::NotFound, format!("no data contract named {name}"))
                .with_run("caster schema list"),
        ),
    }
}

/// `caster schema show` (reads): print the JSON Schema of a data contract.
pub struct SchemaShowOp;

impl Op for SchemaShowOp {
    const NAME: &'static str = "schema.show";
    const CLI: &'static [&'static str] = &["schema", "show"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Print the JSON Schema of a data contract";
    const DATA_CONTRACT: &'static str = "caster.schema.show/1";
    type Input = SchemaShowInput;
    type Output = Out<SchemaShow>;

    fn run(_ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let name = find_contract(&input.name)?;
        let schema = caster_contracts::schema::schema(name)
            .ok_or_else(|| CasterError::new(ErrorCode::NotFound, format!("no data contract named {name}")))?;
        let mut out = SchemaShow::default();
        out.name = name.to_string();
        out.schema = serde_json::to_value(&schema)
            .map_err(|_| CasterError::new(ErrorCode::Internal, "a schema does not serialise"))?;
        Ok(out.into())
    }
}

/// Where `schema dump` writes a contract, relative to its directory: `v<major>/<name>.json`, the layout of the
/// repository's `schemas/` (so `caster schema dump schemas` reproduces it).
pub(crate) fn dump_path(contract: &str) -> Option<String> {
    let (name, major) = contract.rsplit_once('/')?;
    let ok = !name.is_empty()
        && !major.is_empty()
        && major.chars().all(|c| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    ok.then(|| format!("v{major}/{name}.json"))
}

/// `caster schema dump` (reads): write every JSON Schema to a directory.
pub struct SchemaDumpOp;

impl Op for SchemaDumpOp {
    const NAME: &'static str = "schema.dump";
    const CLI: &'static [&'static str] = &["schema", "dump"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Write every JSON Schema to a directory";
    const DATA_CONTRACT: &'static str = "caster.schema.dump/1";
    type Input = SchemaDumpInput;
    type Output = Out<SchemaDump>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        if input.dir.as_os_str().is_empty() {
            return Err(site::usage("schema dump needs a directory"));
        }
        let dir = if input.dir.is_absolute() {
            input.dir.clone()
        } else {
            ctx.cwd.join(&input.dir)
        };
        if dir.exists() && !dir.is_dir() {
            return Err(site::usage(format!("{} is not a directory", dir.display())));
        }
        let mut out = SchemaDump::default();
        out.dir = site::shown(&dir);
        for (name, schema) in caster_contracts::schemas() {
            let rel = dump_path(name)
                .ok_or_else(|| CasterError::new(ErrorCode::Internal, format!("contract {name} has no file name")))?;
            let mut text = serde_json::to_string_pretty(&schema)
                .map_err(|_| CasterError::new(ErrorCode::Internal, "a schema does not serialise"))?;
            text.push('\n');
            let path = rel.split('/').fold(dir.clone(), |p, s| p.join(s));
            caster_io::fsx::atomic_write(&path, text.as_bytes())?;
            out.written.push(rel);
        }
        Ok(out.into())
    }
}

impl RenderText for Out<SchemaList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        for c in &self.0.contracts {
            out.push_str(c);
            out.push('\n');
        }
    }
}

impl RenderText for Out<SchemaShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0.schema, out);
    }
}

impl RenderText for Out<SchemaDump> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "wrote {} schemas under {}", self.0.written.len(), self.0.dir);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// report, version

/// `caster report` (reads): write a redacted diagnostic bundle.
pub struct ReportOp;

impl Op for ReportOp {
    const NAME: &'static str = "report";
    const CLI: &'static [&'static str] = &["report"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Write a redacted diagnostic bundle";
    const DATA_CONTRACT: &'static str = "caster.report/1";
    type Input = ReportInput;
    type Output = Out<ReportOutput>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        crate::report::report(ctx, input.out.as_deref().filter(|p| !p.as_os_str().is_empty())).map(Into::into)
    }
}

/// The versions of this binary.
pub(crate) fn version_output(ctx: &Ctx) -> VersionOutput {
    let mut v = VersionOutput::default();
    v.version = env!("CARGO_PKG_VERSION").to_string();
    v.contract = ENVELOPE.to_string();
    v.target = env!("CASTER_DOCTOR_TARGET").to_string();
    v.commit = option_env!("CASTER_BUILD_COMMIT")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    v.plugin_tree = crate::checks::binary_plugin_tree(ctx);
    v
}

/// `caster version` (reads): print the versions of caster and its contracts.
pub struct VersionOp;

impl Op for VersionOp {
    const NAME: &'static str = "version";
    const CLI: &'static [&'static str] = &["version"];
    const FAMILY: Family = Family::Meta;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Print the versions of caster and its contracts";
    const DATA_CONTRACT: &'static str = "caster.version/1";
    type Input = VersionInput;
    type Output = Out<VersionOutput>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        Ok(version_output(ctx).into())
    }
}

impl RenderText for Out<ReportOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let r = &self.0;
        let _ = writeln!(
            out,
            "wrote {} ({}; {} redactions)",
            r.path,
            r.included.join(", "),
            r.redactions
        );
    }
}

impl RenderText for Out<VersionOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let v = &self.0;
        let _ = writeln!(out, "caster {} ({}, {})", v.version, v.contract, v.target);
        if let Some(c) = &v.commit {
            let _ = writeln!(out, "commit {c}");
        }
        if let Some(t) = &v.plugin_tree {
            let _ = writeln!(out, "plugin tree {t}");
        }
    }
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<DoctorOp>();
    r.add::<ConfigShowOp>();
    r.add::<ConfigGetOp>();
    r.add::<ConfigValidateOp>();
    r.add::<ConfigPathsOp>();
    r.add::<ConfigExplainOp>();
    r.add::<ConfigMigrateOp>();
    r.add::<SchemaListOp>();
    r.add::<SchemaShowOp>();
    r.add::<SchemaDumpOp>();
    r.add::<ReportOp>();
    r.add::<VersionOp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_dump_paths_follow_the_repository_layout() {
        assert_eq!(
            dump_path("caster.status.card/1").as_deref(),
            Some("v1/caster.status.card.json")
        );
        assert_eq!(dump_path("caster/1").as_deref(), Some("v1/caster.json"));
        assert_eq!(dump_path("bad"), None);
        assert_eq!(dump_path("../x/1"), None);
    }

    #[test]
    fn doctor_find_contract_accepts_a_name_without_major() {
        assert_eq!(find_contract("caster.status.card").unwrap(), "caster.status.card/1");
        assert_eq!(find_contract("caster.doctor/1").unwrap(), "caster.doctor/1");
        assert_eq!(find_contract("nope").unwrap_err().code, ErrorCode::NotFound);
    }

    #[test]
    fn doctor_fix_plan_lists_failures_first_once() {
        let mk = |id: &str, s: CheckStatus, fix: &str| {
            let mut r = CheckResult::new(id, "X", s, "m");
            r.fix = Some(fix.into());
            r
        };
        let checks = vec![
            mk("A1", CheckStatus::Warn, "w"),
            mk("A2", CheckStatus::Fail, "f"),
            mk("A3", CheckStatus::Fail, "f"),
            mk("A4", CheckStatus::Pass, "p"),
        ];
        assert_eq!(fix_plan(&checks), vec!["f", "w"]);
    }
}
