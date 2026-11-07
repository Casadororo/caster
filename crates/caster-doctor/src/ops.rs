//! The ops of this crate (architecture §8.2): doctor, config, schema, report and version.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2). The bodies are
//! slice A7's; until then each `Output` renders as JSON text.

use caster_contracts::CasterError;
use caster_contracts::adopt::DoctorReport;
use caster_contracts::config::KeyDoc;
use caster_contracts::input::{
    ConfigExplainInput, ConfigGetInput, ConfigMigrateInput, ConfigPathsInput, ConfigShowInput, ConfigValidateInput,
    DoctorInput, ReportInput, SchemaDumpInput, SchemaListInput, SchemaShowInput, VersionInput,
};
use caster_contracts::meta::{
    ConfigGet, ConfigMigrate, ConfigPaths, ConfigShow, ConfigValidate, ReportOutput, SchemaDump, SchemaList,
    SchemaShow, VersionOutput,
};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, render_json};

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
}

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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
}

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
        todo!("A7")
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
}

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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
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

    fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        todo!("A7")
    }
}

// Placeholder text renderings: JSON until slice A7 writes the compact text forms.

impl RenderText for Out<DoctorReport> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ConfigShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ConfigGet> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ConfigValidate> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ConfigPaths> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<KeyDoc> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ConfigMigrate> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SchemaList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SchemaShow> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<SchemaDump> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<ReportOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
    }
}

impl RenderText for Out<VersionOutput> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(&self.0, out);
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
