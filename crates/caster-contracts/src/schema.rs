//! The data contract catalog (architecture §6.4): every contract name with the type whose JSON Schema
//! (draft 2020-12) `xtask schemas` writes to `schemas/v1/<contract>.json`.

use crate::config::KeyDoc;
use crate::{
    adopt, economy, engine, envelope, error, flow, ledger, measure, meta, owner, proof, report, review, session, state,
};
use schemars::{JsonSchema, Schema};

/// The schema of an output contract: generated for serialisation, so every field caster always writes is
/// `required` (a field with `skip_serializing_if` is not), and a payload that drops one fails validation.
pub fn output_schema<T: JsonSchema>() -> Schema {
    schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn s<T: JsonSchema>() -> Schema {
    output_schema::<T>()
}

/// The schema of a contract caster reads from others (a reviewer's record): generated for deserialisation, so a
/// field caster fills with its default is not required.
fn input<T: JsonSchema>() -> Schema {
    schemars::schema_for!(T)
}

/// A builder of one contract's JSON Schema.
pub type SchemaFn = fn() -> Schema;

/// Every data contract and the function that builds its schema. One entry per contract; the names are the
/// `DATA_CONTRACT` of the ops of architecture §8.2, plus the envelope, the error, the ledger line, the review
/// record, the exam (`specialists/<id>/proof/exam.toml`, docs/design/specialists.md §3.3) and the receipt (the
/// ledger line `proof.ran`, §7.3 step 9).
pub const CATALOG: &[(&str, SchemaFn)] = &[
    ("caster/1", s::<envelope::Envelope>),
    ("caster.error/1", s::<error::CasterError>),
    ("caster.ledger/1", s::<ledger::LedgerLine>),
    ("caster.review/1", input::<review::Review>),
    ("caster.exam/1", input::<proof::Exam>),
    ("caster.receipt/1", s::<proof::Receipt>),
    // adopt
    ("caster.init/1", s::<adopt::InitOutput>),
    ("caster.setup/1", s::<adopt::SetupOutput>),
    ("caster.uninstall/1", s::<adopt::UninstallOutput>),
    ("caster.rollback/1", s::<adopt::RollbackOutput>),
    ("caster.adopt.commit/1", s::<adopt::AdoptCommitOutput>),
    // doctor, config, schema, report, version
    ("caster.doctor/1", s::<adopt::DoctorReport>),
    ("caster.config.show/1", s::<meta::ConfigShow>),
    ("caster.config.get/1", s::<meta::ConfigGet>),
    ("caster.config.validate/1", s::<meta::ConfigValidate>),
    ("caster.config.paths/1", s::<meta::ConfigPaths>),
    ("caster.config.explain/1", s::<KeyDoc>),
    ("caster.config.migrate/1", s::<meta::ConfigMigrate>),
    ("caster.schema.list/1", s::<meta::SchemaList>),
    ("caster.schema.show/1", s::<meta::SchemaShow>),
    ("caster.schema.dump/1", s::<meta::SchemaDump>),
    ("caster.report/1", s::<meta::ReportOutput>),
    ("caster.version/1", s::<meta::VersionOutput>),
    ("caster.help/1", s::<meta::HelpOutput>),
    ("caster.completions/1", s::<meta::CompletionsOutput>),
    // state
    ("caster.status/1", s::<state::StatusSnapshot>),
    ("caster.status.card/1", s::<state::StatusCard>),
    ("caster.next/1", s::<state::NextOutput>),
    ("caster.slice.list/1", s::<state::SliceList>),
    ("caster.slice.show/1", s::<state::SliceDetail>),
    ("caster.slice.explain/1", s::<state::StageExplain>),
    ("caster.slice.new/1", s::<state::SliceNewOutput>),
    ("caster.session.list/1", s::<session::SessionList>),
    ("caster.session.feed/1", s::<session::SessionFeed>),
    ("caster.budget/1", s::<economy::Budget>),
    ("caster.quota/1", s::<economy::QuotaOutput>),
    ("caster.recover/1", s::<state::RecoverOutput>),
    ("caster.specialist.list/1", s::<state::SpecialistList>),
    ("caster.specialist.show/1", s::<state::SpecialistDetail>),
    ("caster.specialist.hire/1", s::<adopt::SpecialistHireOutput>),
    ("caster.proof.show/1", s::<state::ProofShow>),
    ("caster.evidence.file/1", s::<state::EvidenceFileOutput>),
    // brief, lane, gate, accept
    ("caster.brief.new/1", s::<flow::BriefNewOutput>),
    ("caster.brief.lint/1", s::<flow::BriefLint>),
    ("caster.brief.show/1", s::<flow::BriefShow>),
    ("caster.brief.commit/1", s::<flow::BriefCommitOutput>),
    ("caster.lane.plan/1", s::<flow::LanePlan>),
    ("caster.lane.setup/1", s::<flow::LaneSetupOutput>),
    ("caster.lane.commit/1", s::<flow::LaneCommitOutput>),
    ("caster.lane.report/1", s::<report::LaneReportOutput>),
    ("caster.lane.show/1", s::<report::LaneShow>),
    ("caster.lane.list/1", s::<state::LaneList>),
    ("caster.lane.clean/1", s::<flow::LaneCleanOutput>),
    ("caster.gate.run/1", s::<flow::GateRunOutput>),
    ("caster.gate.last/1", s::<flow::GateLast>),
    ("caster.gate.install/1", s::<flow::GateInstallOutput>),
    ("caster.accept/1", s::<flow::AcceptanceResult>),
    // review, merge, push
    ("caster.review.packet/1", s::<flow::ReviewPacket>),
    ("caster.review.record/1", s::<review::ReviewRecordOutput>),
    ("caster.review.decide/1", s::<review::ReviewDecideOutput>),
    ("caster.review.check/1", s::<review::ReviewCheck>),
    ("caster.review.show/1", s::<review::ReviewShow>),
    ("caster.merge.plan/1", s::<flow::MergePlan>),
    ("caster.merge.stage/1", s::<flow::MergeStage>),
    ("caster.merge.finish/1", s::<flow::MergeResult>),
    ("caster.merge.abort/1", s::<flow::MergeAbort>),
    ("caster.push/1", s::<flow::PushResult>),
    // owner
    ("caster.ask.add/1", s::<owner::AskAdd>),
    ("caster.ask.list/1", s::<owner::AskList>),
    ("caster.ask.answer/1", s::<owner::AskAnswer>),
    ("caster.ask.release/1", s::<owner::AskRelease>),
    ("caster.ask.board/1", s::<owner::AskBoard>),
    ("caster.decision.add/1", s::<owner::DecisionAdd>),
    ("caster.decision.list/1", s::<owner::DecisionList>),
    ("caster.owner.state/1", s::<state::OwnerState>),
    ("caster.owner.act/1", s::<owner::OwnerActOutput>),
    ("caster.charter.open/1", s::<owner::CharterOpenOutput>),
    ("caster.queue.note/1", s::<owner::QueueNote>),
    ("caster.queue.show/1", s::<owner::QueueShow>),
    // measure, workflow
    ("caster.measure.cost/1", s::<measure::CostReport>),
    ("caster.measure.timeline/1", s::<measure::Timeline>),
    ("caster.measure.context/1", s::<measure::InitContext>),
    ("caster.measure.forks/1", s::<measure::ForkReport>),
    ("caster.workflow.render/1", s::<flow::WorkflowRender>),
    // engine
    ("caster.engine.start/1", s::<engine::EngineStartOutput>),
    ("caster.engine.stop/1", s::<engine::EngineStopOutput>),
    ("caster.engine.status/1", s::<engine::EngineStatus>),
];

/// `(contract name, schema)` for every data contract, in catalog order.
pub fn schemas() -> Vec<(&'static str, Schema)> {
    CATALOG.iter().map(|(name, build)| (*name, build())).collect()
}

/// The schema of one contract.
pub fn schema(name: &str) -> Option<Schema> {
    CATALOG.iter().find(|(n, _)| *n == name).map(|(_, build)| build())
}

/// The names of every data contract, in catalog order.
pub fn contract_names() -> impl Iterator<Item = &'static str> {
    CATALOG.iter().map(|(name, _)| *name)
}
