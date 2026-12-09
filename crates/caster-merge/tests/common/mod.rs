//! Shared test support: a fixture repository with a bare origin, an ops dir beside it, a context whose git
//! calls run under the fixture's hermetic environment (build plan §1.6), and a recording `FakeGate`.

#![allow(dead_code)]

use caster_contracts::flow::{GateMode, GateRecord, GateResult};
use caster_contracts::input::{
    MergeAbortInput, MergeFinishInput, MergePlanInput, MergeStageInput, PushInput, ReviewCheckInput, ReviewDecideInput,
    ReviewPacketInput, ReviewRecordInput, ReviewShowInput,
};
use caster_contracts::ledger::{
    ActKind, CharterOpened, Event, LedgerLine, OwnerAct, Provenance, Role, Source, TtyProvenance,
};
use caster_contracts::review::DecisionValue;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::Project;
use caster_io::gatelog;
use caster_io::ledger::{Filter, Ledger};
use caster_merge::{
    MergeAbortOp, MergeFinishOp, MergePlanOp, MergeStageOp, PushOp, ReviewCheckOp, ReviewDecideOp, ReviewPacketOp,
    ReviewRecordOp, ReviewShowOp,
};
use caster_op::fakes::{self, FakeGate};
use caster_op::{Capabilities, ConfigSource, Ctx, EnvFacts, Op, ProjectHandle};
use caster_testkit::FixtureRepo;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The verify command of every fixture config.
pub const VERIFY: &str = "echo verify";

/// A complete `caster.toml` with `extra` appended to `[git]` and any later sections.
pub fn config(git_extra: &str, rest: &str) -> String {
    format!(
        "schema = 1\n\n[project]\nid = \"fixture\"\n\n[git]\n{git_extra}\n\n[gate]\nverify = \"{VERIFY}\"\n\n{rest}\n"
    )
}

/// The config of most tests: no private-origin check.
pub fn public_config() -> String {
    config("require_private = false", "")
}

/// A fixture repository and what the ops need around it.
pub struct World {
    pub repo: FixtureRepo,
    pub ops: PathBuf,
    pub gate: Arc<FakeGate>,
}

impl World {
    pub fn new(repo: FixtureRepo) -> Self {
        let ops = repo.scratch().join("ops");
        Self {
            repo,
            ops,
            gate: Arc::new(FakeGate::new()),
        }
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The fixture's hermetic git variables plus `extra`.
    pub fn env(&self, extra: &[(&str, &str)]) -> EnvFacts {
        let mut vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        EnvFacts::from_vars(vars, false, false)
    }

    /// A context at the main root, with the committed config, every capability and the recording gate.
    pub fn ctx(&self) -> Ctx {
        self.ctx_with(&[])
    }

    pub fn ctx_with(&self, extra: &[(&str, &str)]) -> Ctx {
        let mut ctx = fakes::ctx(self.root());
        ctx.env = self.env(extra);
        ctx.caps = Capabilities::all();
        let p = Project::load(&self.root().join("caster.toml")).expect("the fixture caster.toml loads");
        ctx.project = Some(ProjectHandle::new(
            p.cfg,
            ConfigSource::MainRoot,
            p.root,
            p.main_root,
            self.ops.clone(),
        ));
        ctx.providers.gate = self.gate.clone();
        ctx
    }

    /// A receipt of `id` at `lane_head` (measured on the integration head `main`), by the proof step `step`, with one
    /// run per `(item, result, note)`, labelled `passed` when every run passed, else `failed`. Each run that did not
    /// pass names an evidence directory. [`World::proof_step`] records it so it counts.
    pub fn receipt(
        &self,
        id: &str,
        step: &str,
        lane_head: &str,
        runs: &[(&str, caster_contracts::proof::ItemResult, &str)],
    ) -> caster_contracts::proof::Receipt {
        use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
        let mut r = Receipt::default();
        r.id = id.to_string();
        r.step = step.to_string();
        r.lane_head = lane_head.to_string();
        r.integration = self.repo.git(&["rev-parse", "main"]);
        for (item, result, note) in runs {
            let mut i = ReceiptItem::default();
            i.item = (*item).to_string();
            i.result = *result;
            i.note = (*note).to_string();
            if *result != ItemResult::Pass {
                i.evidence = format!("evidence/{id}/{}/{item}", &lane_head[..8.min(lane_head.len())]);
            }
            r.items.push(i);
        }
        r.label = if r.items.iter().all(|i| i.result == ItemResult::Pass) {
            ReceiptLabel::Passed
        } else {
            ReceiptLabel::Failed
        };
        r
    }

    pub fn ledger(&self) -> Vec<LedgerLine> {
        Ledger::open(&self.ops).unwrap().read(&Filter::default()).unwrap()
    }

    pub fn kinds(&self) -> Vec<&'static str> {
        self.ledger().iter().map(|l| l.event.kind()).collect()
    }

    /// An owner act with a TTY provenance.
    pub fn owner_act(&self, act: OwnerAct) {
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(fakes::epoch(), Event::OwnerAct(act), Source::cli("owner", Role::Owner))
            .unwrap();
    }

    pub fn allow_protected(&self, id: &str, paths: &[&str]) {
        let mut act = OwnerAct::default();
        act.act = ActKind::AllowProtected;
        act.id = Some(id.to_string());
        act.paths = paths.iter().map(|p| (*p).to_string()).collect();
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// An `allow_protected` act bound to commit `sha`, as `allow-protected --sha` records it (in full), with no check
    /// that a refusal names it.
    pub fn allow_protected_at(&self, id: &str, sha: &str, paths: &[&str]) {
        let mut act = OwnerAct::default();
        act.act = ActKind::AllowProtected;
        act.id = Some(id.to_string());
        act.sha = Some(sha.to_string());
        act.paths = paths.iter().map(|p| (*p).to_string()).collect();
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// An `allow_protected` act bound to commit `sha` with `loosen` entries (`<item>.<field>=<value>`), as
    /// `allow-protected --sha --loosen` records it, with no check that a refusal names the commit.
    pub fn allow_loosen_at(&self, id: &str, sha: &str, paths: &[&str], loosen: &[&str]) {
        let mut act = OwnerAct::default();
        act.act = ActKind::AllowProtected;
        act.id = Some(id.to_string());
        act.sha = Some(sha.to_string());
        act.paths = paths.iter().map(|p| (*p).to_string()).collect();
        act.loosen = loosen.iter().map(|l| (*l).to_string()).collect();
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// The owner's `accept` of slice `id`'s candidate goldens bound to commit `sha`, as `caster baseline accept`
    /// records it (in full), with no check that a refusal names it; `provenance` false makes a line that is no act.
    pub fn accept_at(&self, id: &str, sha: &str, provenance: bool) {
        let mut act = OwnerAct::default();
        act.act = ActKind::Accept;
        act.id = Some(id.to_string());
        act.sha = Some(sha.to_string());
        act.provenance = provenance.then(|| Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// Appends a `proof.ran` receipt to the ledger, as the engine records one.
    pub fn proof_ran(&self, receipt: caster_contracts::proof::Receipt) {
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(fakes::epoch(), Event::ProofRan(receipt), Source::engine())
            .unwrap();
    }

    /// What the engine's proof step leaves for `receipt`: its `proof.ran` line, then its done step record (named by
    /// the receipt's `step`) holding the pair and the line's digest, so the receipt counts
    /// (`caster_io::receipts::Receipts::index`).
    pub fn proof_step(&self, receipt: caster_contracts::proof::Receipt) {
        use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
        let mut pair = StepProof::default();
        pair.lane_head = receipt.lane_head.clone();
        pair.integration = receipt.integration.clone();
        pair.subject = receipt.subject.clone();
        pair.receipt = caster_io::receipts::receipt_digest(&receipt);
        let mut rec = StepRecord::default();
        rec.v = 1;
        rec.step = receipt.step.clone();
        rec.kind = StepKind::Proof;
        rec.slice = Some(receipt.id.clone());
        rec.state = StepState::Done;
        rec.proof = Some(pair);
        self.proof_ran(receipt);
        let path = caster_io::opsfs::steps_dir(&self.ops).join(format!("{}.json", rec.step));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        caster_io::opsfs::write_json(&path, &rec).unwrap();
    }

    /// What the engine's proof step leaves for a kill table (§7.6): its `ratchet.ran` line, then its done step record
    /// (named by the table's `step`) holding the pair and the line's digest, so the table counts
    /// (`caster_io::receipts::KillTables::index`).
    pub fn kill_step(&self, table: caster_contracts::proof::KillTable) {
        use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
        let mut pair = StepProof::default();
        pair.lane_head = table.lane_head.clone();
        pair.integration = table.integration.clone();
        pair.subject = table.subject.clone();
        pair.kill_table = caster_io::receipts::kill_table_digest(&table);
        let mut rec = StepRecord::default();
        rec.v = 1;
        rec.step = table.step.clone();
        rec.kind = StepKind::Proof;
        rec.slice = Some(table.id.clone());
        rec.state = StepState::Done;
        rec.proof = Some(pair);
        self.ratchet_ran(table);
        let path = caster_io::opsfs::steps_dir(&self.ops).join(format!("{}.json", rec.step));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        caster_io::opsfs::write_json(&path, &rec).unwrap();
    }

    /// What one engine proof step leaves when it records both `receipt` and `table` (the kill table of the candidate
    /// goldens it kept, SP19.d): both lines, then its done step record (the receipt's `step`) holding the pair and both
    /// digests, so both count.
    pub fn proof_and_kill_step(
        &self,
        receipt: caster_contracts::proof::Receipt,
        mut table: caster_contracts::proof::KillTable,
    ) {
        use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
        table.step = receipt.step.clone();
        table.lane_head = receipt.lane_head.clone();
        table.integration = receipt.integration.clone();
        table.subject = receipt.subject.clone();
        let mut pair = StepProof::default();
        pair.lane_head = receipt.lane_head.clone();
        pair.integration = receipt.integration.clone();
        pair.subject = receipt.subject.clone();
        pair.receipt = caster_io::receipts::receipt_digest(&receipt);
        pair.kill_table = caster_io::receipts::kill_table_digest(&table);
        let mut rec = StepRecord::default();
        rec.v = 1;
        rec.step = receipt.step.clone();
        rec.kind = StepKind::Proof;
        rec.slice = Some(receipt.id.clone());
        rec.state = StepState::Done;
        rec.proof = Some(pair);
        self.proof_ran(receipt);
        self.ratchet_ran(table);
        let path = caster_io::opsfs::steps_dir(&self.ops).join(format!("{}.json", rec.step));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        caster_io::opsfs::write_json(&path, &rec).unwrap();
    }

    /// Appends a `ratchet.ran` line to the ledger, as the engine records one, with no step record behind it.
    pub fn ratchet_ran(&self, table: caster_contracts::proof::KillTable) {
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(fakes::epoch(), Event::RatchetRan(table), Source::engine())
            .unwrap();
    }

    /// A kill table of `id` at the lane head `sha` (step `step`), each row of `rows` an (item, against, ok) triple.
    pub fn kill_table(
        &self,
        id: &str,
        sha: &str,
        step: &str,
        rows: &[(&str, &str, bool)],
    ) -> caster_contracts::proof::KillTable {
        use caster_contracts::proof::{KillExpect, KillRow, KillTable};
        let mut t = KillTable::default();
        t.id = id.into();
        t.step = step.into();
        t.lane_head = sha.into();
        t.integration = self.repo.git(&["rev-parse", "main"]).trim().to_string();
        t.subject = sha.into();
        t.exam = vec![ALPHA_EXAM_PATH.into()];
        t.rows = rows
            .iter()
            .map(|(item, against, ok)| {
                let mut r = KillRow::default();
                r.item = (*item).into();
                r.against = (*against).into();
                r.expect = if against.contains("golden") {
                    KillExpect::Pass
                } else {
                    KillExpect::Fail
                };
                r.value = Some(if *ok { 0.0 } else { 1.0 });
                r.ok = *ok;
                r
            })
            .collect();
        t
    }

    /// A passing kill table of `id` at its lane head `sha`, recorded as the engine's proof step does: what lets a slice
    /// that changes exam data stage (`RATCHET`, §7.6).
    pub fn killed(&self, id: &str, sha: &str) {
        let step = format!("20260101-002-proof-{id}-{}", &sha[..8.min(sha.len())]);
        let t = self.kill_table(id, sha, &step, &[("alpha.edge", "golden/alpha.shot", true)]);
        self.kill_step(t);
    }

    /// The commit the latest `merge.refused` of `id` records, empty when there is none.
    pub fn refused_sha(&self, id: &str) -> String {
        self.ledger()
            .into_iter()
            .filter_map(|l| match l.event {
                Event::MergeRefused(r) if r.id == id => Some(r.sha),
                _ => None,
            })
            .next_back()
            .unwrap_or_default()
    }

    /// The owner act `charter open <specialist>` with a TTY provenance, at the time every fixture act has.
    pub fn charter_act(&self, specialist: &str) {
        let mut act = OwnerAct::default();
        act.act = ActKind::Charter;
        act.specialist = Some(specialist.to_string());
        act.reason = Some("tighten the canon".into());
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// The owner act `specialist hire <specialist>`, with a TTY provenance when `provenance`, at the time every
    /// fixture act has: the act whose records open the specialist's preparation slices and the Head's slices for
    /// its instruments (docs/design/specialists.md §6.1).
    pub fn hire_act(&self, specialist: &str, provenance: bool) {
        let mut act = OwnerAct::default();
        act.act = ActKind::Hire;
        act.specialist = Some(specialist.to_string());
        act.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
        act.provenance = provenance.then(|| Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// A `charter.opened` record of `id` for `specialist` naming the act at the fixture acts' time, with no act
    /// written.
    pub fn charter_record(&self, id: &str, specialist: &str) {
        self.charter_record_naming(id, specialist, 0);
    }

    /// A `charter.opened` record of `id` for `specialist` naming an act `minutes` after the fixture acts' time, with
    /// no act written.
    pub fn charter_record_naming(&self, id: &str, specialist: &str, minutes: i64) {
        let mut c = CharterOpened::default();
        c.id = id.to_string();
        c.specialist = specialist.to_string();
        c.act = serde_json::to_value(fakes::epoch() + chrono::Duration::minutes(minutes))
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();
        Ledger::open(&self.ops)
            .unwrap()
            .append_at(
                fakes::epoch(),
                Event::CharterOpened(c),
                Source::cli("charter.open", Role::Owner),
            )
            .unwrap();
    }

    /// What `caster charter open <specialist>` writes for `id`: the owner act, then its `charter.opened` record.
    pub fn open_charter(&self, id: &str, specialist: &str) {
        self.charter_act(specialist);
        self.charter_record(id, specialist);
    }

    pub fn attest_private(&self, url: &str) {
        let mut act = OwnerAct::default();
        act.act = ActKind::AttestPrivate;
        act.remote_url = Some(url.to_string());
        act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        self.owner_act(act);
    }

    /// A gate pass for the integration HEAD's tree with the fixture's verify, as the gate provider records it.
    pub fn seed_gate_pass(&self) {
        let tree = self.repo.git(&["rev-parse", "HEAD^{tree}"]);
        let mut r = GateRecord::default();
        r.result = GateResult::Pass;
        r.tree = tree;
        r.mode = GateMode::Full;
        r.seconds = 1;
        r.ts = fakes::epoch();
        r.verify_sha8 = gatelog::verify_digest(VERIFY);
        gatelog::append(&self.root().join(".git"), &r).unwrap();
    }

    /// The push URL of the origin.
    pub fn origin_url(&self) -> String {
        self.repo.git(&["remote", "get-url", "--push", "origin"])
    }

    /// Writes a reviewer's final message for `id` at `sha` with `findings` findings, and returns its path.
    pub fn review_file(&self, id: &str, sha: &str, findings: u32) -> PathBuf {
        let list: Vec<Value> = (1..=findings)
            .map(|n| {
                json!({"n": n, "severity": if n == 1 { "MUST" } else { "SHOULD" }, "lens": "correctness",
                       "file": format!("src/{n}.rs"), "line": n * 10, "summary": format!("finding {n}"),
                       "evidence": "seen in the diff", "failure_scenario": "a wrong result", "fix": "fix it",
                       "decision": null})
            })
            .collect();
        let review = json!({"id": id, "sha": sha, "reviewer": "sonnet",
            "lenses": [{"name": "correctness", "score": 8}, {"name": "tests", "score": 7}],
            "verdict": "merge_with_fixes", "confirmed": "the change matches the brief",
            "findings": list, "also": []});
        let text = format!(
            "Review done.\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&review).unwrap()
        );
        let path = self
            .repo
            .scratch()
            .join(format!("review-{}-{}.md", id, &sha[..7.min(sha.len())]));
        std::fs::write(&path, text).unwrap();
        path
    }

    // The ops, called with the context of this world.

    pub fn packet(&self, id: &str) -> Result<caster_contracts::flow::ReviewPacket, CasterError> {
        let mut i = ReviewPacketInput::default();
        i.id = id.into();
        ReviewPacketOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn record(&self, id: &str, file: &Path) -> Result<caster_contracts::review::ReviewRecordOutput, CasterError> {
        let mut i = ReviewRecordInput::default();
        i.id = id.into();
        i.file = Some(file.to_path_buf());
        ReviewRecordOp::run(&self.ctx(), i).map(|o| o.0)
    }

    /// Records a review of `id` at its lane head with `findings` findings.
    pub fn review_at_head(&self, id: &str, findings: u32) {
        let sha = self.repo.lane_head(id).expect("a lane").to_string();
        let file = self.review_file(id, &sha, findings);
        self.record(id, &file).expect("the review records");
    }

    pub fn decide(
        &self,
        id: &str,
        n: u32,
        d: DecisionValue,
    ) -> Result<caster_contracts::review::ReviewDecideOutput, CasterError> {
        let mut i = ReviewDecideInput::default();
        i.id = id.into();
        i.n = n;
        i.decision = d;
        i.reason = Some(format!("decision {n}"));
        ReviewDecideOp::run(&self.ctx(), i).map(|o| o.0)
    }

    /// Decides every finding of a review `fix`.
    pub fn decide_all(&self, id: &str, findings: u32) {
        for n in 1..=findings {
            self.decide(id, n, DecisionValue::Fix).unwrap();
        }
    }

    pub fn check(&self, id: Option<&str>) -> Result<caster_contracts::review::ReviewCheck, CasterError> {
        let mut i = ReviewCheckInput::default();
        i.id = id.map(Into::into);
        i.all = id.is_none();
        ReviewCheckOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn show(&self, id: &str, digest: bool) -> Result<caster_contracts::review::ReviewShow, CasterError> {
        let mut i = ReviewShowInput::default();
        i.id = id.into();
        i.digest = digest;
        ReviewShowOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn plan(&self, ids: &[&str]) -> Result<caster_contracts::flow::MergePlan, CasterError> {
        let mut i = MergePlanInput::default();
        i.ids = ids.iter().map(|s| (*s).to_string()).collect();
        MergePlanOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn stage(&self, id: &str) -> Result<caster_contracts::flow::MergeStage, CasterError> {
        let mut i = MergeStageInput::default();
        i.id = id.into();
        MergeStageOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn finish(&self, id: &str) -> Result<caster_contracts::flow::MergeResult, CasterError> {
        let mut i = MergeFinishInput::default();
        i.id = id.into();
        i.summary = Some(format!("Merge {id} work"));
        MergeFinishOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn abort(&self, id: &str) -> Result<caster_contracts::flow::MergeAbort, CasterError> {
        let mut i = MergeAbortInput::default();
        i.id = id.into();
        MergeAbortOp::run(&self.ctx(), i).map(|o| o.0)
    }

    pub fn push_with(&self, ctx: &Ctx) -> Result<caster_contracts::flow::PushResult, CasterError> {
        PushOp::run(ctx, PushInput::default()).map(|o| o.0)
    }

    pub fn push(&self) -> Result<caster_contracts::flow::PushResult, CasterError> {
        self.push_with(&self.ctx())
    }

    /// Reviews, decides, stages and finishes `id` (one finding, decided `fix`).
    pub fn merge(&self, id: &str) -> caster_contracts::flow::MergeResult {
        self.review_at_head(id, 1);
        self.decide_all(id, 1);
        self.stage(id).expect("the stage passes");
        self.finish(id).expect("the finish passes")
    }

    pub fn status(&self) -> String {
        std::fs::read_to_string(self.root().join("docs/process/STATUS.md")).unwrap_or_default()
    }

    pub fn dirty(&self) -> String {
        self.repo.git(&["status", "--porcelain"])
    }
}

/// The error code of a failed op.
pub fn code<T: std::fmt::Debug>(r: Result<T, CasterError>) -> ErrorCode {
    r.expect_err("the op is refused").code
}

/// A project with the Head and two specialists, `alpha` and `beta`, each chartering a track (`CORE0`, `DOC0`,
/// `ART0`), and the instrument glob `bench/judges/**` (docs/design/specialists.md §3.1).
pub fn charter_config() -> String {
    format!(
        "schema = 2\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n\n[gate]\nverify = \"{VERIFY}\"\n\n\
         [proof]\ninstrument_paths = [\"bench/judges/**\"]\n\n\
         [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\nowns = [\"src/core/**\"]\n\n\
         [specialists.alpha]\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/guide/**\"]\n\n\
         [specialists.beta]\nslices = [\"ART*\"]\ncharter = \"ART0\"\nowns = [\"assets/**\"]\n"
    )
}

/// The exam of `alpha` in [`charter_config`]'s project.
pub const ALPHA_EXAM_PATH: &str = "specialists/alpha/proof/exam.toml";

/// An exam of `alpha` that lints clean under [`charter_config`] (docs/design/specialists.md §3.3): one judge item
/// run by an instrument under `bench/judges/**`, with no threshold yet (legal: it fails closed when it runs).
pub const ALPHA_EXAM: &str =
    "[items.\"alpha.style\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"bench/judges/style.py\"\n";

/// A pushed repository of [`charter_config`] with one lane per `(slice, files)`, each with its committed brief.
pub fn charter_world(lanes: &[(&str, &[(&str, &str)])]) -> World {
    let mut repo = FixtureRepo::new("main").config(&charter_config());
    for (id, _) in lanes {
        repo = repo.brief(id);
    }
    repo = repo.push();
    for (id, files) in lanes {
        repo = repo.lane(id, files);
    }
    World::new(repo)
}

/// A repository with a committed config and brief for each slice, pushed, then one lane per slice writing
/// `src/<id>.txt`.
pub fn world_with_lanes(cfg: &str, ids: &[&str]) -> World {
    let mut repo = FixtureRepo::new("main").config(cfg);
    for id in ids {
        repo = repo.brief(id);
    }
    repo = repo.push();
    for id in ids {
        let path = format!("src/{}.txt", id.to_lowercase());
        repo = repo.lane(id, &[(path.as_str(), "lane work\n")]);
    }
    World::new(repo)
}
