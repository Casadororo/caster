//! Contract tests: serde round trips, the documented shapes, the schema catalog, error codes and op inputs.

use caster_contracts::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Debug;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(v: &T) -> T {
    let text = serde_json::to_string(v).expect("serialises");
    let back: T = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
    assert_eq!(&back, v, "round trip of {text}");
    back
}

/// Checks that `T` deserialises from `{}` (serde defaults) and round-trips. Returns the type's name.
fn from_empty<T: Serialize + DeserializeOwned + PartialEq + Debug>() -> &'static str {
    let name = std::any::type_name::<T>();
    let v: T = serde_json::from_str("{}").unwrap_or_else(|e| panic!("{name} from {{}}: {e}"));
    round_trip(&v);
    name.rsplit("::").next().unwrap()
}

macro_rules! all_from_empty {
    ($($t:ty),* $(,)?) => { vec![$(from_empty::<$t>()),*] };
}

#[test]
fn every_contract_struct_round_trips_and_reads_from_empty_object() {
    use caster_contracts::{
        adopt::*, config::*, economy::*, engine::*, envelope::*, error::*, exec::*, flow::*, hook::*, ids::*, input::*,
        ledger::*, locale::*, measure::*, meta::*, owner::*, proof::*, report::*, review::*, rules::*, session::*,
        state::*,
    };
    let tested: BTreeSet<&str> = all_from_empty![
        // adopt
        TxnStep,
        TxnPlan,
        JsonEdit,
        TxnResult,
        TxnSummary,
        CheckResult,
        RuleStatus,
        DoctorReport,
        PluginInfo,
        InitOutput,
        SetupOutput,
        UninstallOutput,
        RollbackOutput,
        AdoptCommitOutput,
        SpecialistHireOutput,
        // config
        ProjectConfig,
        ProjectSection,
        LaneBranchGlob,
        GitSection,
        GuardSection,
        IdsSection,
        CommitsSection,
        PathsSection,
        GateSection,
        LaneSection,
        BriefSection,
        ReviewSection,
        MergeSection,
        RoleModel,
        RolesSection,
        OwnerSection,
        OwnerGate,
        OrchestratorSection,
        EngineSection,
        DenyBashRule,
        PolicySection,
        MeasureSection,
        SpecialistSection,
        SpecialistClass,
        ProducedPath,
        ProofSection,
        QuestionsSection,
        UserConfig,
        ClaudeSection,
        OpsSection,
        UserProject,
        QuotaSection,
        ConfigFinding,
        KeyDoc,
        // economy
        Window,
        Usage,
        QuotaPoint,
        TokenUsage,
        CostWeights,
        BudgetCfg,
        CostRow,
        Pace,
        Calibration,
        Budget,
        QuotaOutput,
        // envelope, error
        Envelope,
        Meta,
        Warning,
        Remediation,
        CasterError,
        // exec
        ExecEvent,
        // flow
        BriefSectionText,
        AcceptanceCheck,
        Brief,
        LintFinding,
        BriefLintRow,
        BriefLint,
        BriefNewOutput,
        BriefShow,
        BriefCommitOutput,
        PlannedSlice,
        SliceRoute,
        Plan,
        LanePlan,
        StepTiming,
        LaneSetupOutput,
        LaneCommitOutput,
        LaneCleanOutput,
        BuildCache,
        GateRecord,
        GateRunOutput,
        GateLast,
        GateInstallOutput,
        AcceptanceRun,
        AcceptanceResult,
        ReviewPacket,
        PacketRubricItem,
        PacketEvidence,
        PacketAffected,
        MergePlanRow,
        MergePlan,
        MergeStage,
        MergeResult,
        MergeAbort,
        PrivateCheck,
        PushResult,
        WorkflowRender,
        // hook, ids
        HookInput,
        HookSpecificOutput,
        HookOutput,
        PreToolUseOutput,
        SliceId,
        // inputs
        InitInput,
        SetupInput,
        UninstallInput,
        RollbackInput,
        AdoptCommitInput,
        EngineStartInput,
        EngineStopInput,
        EngineStatusInput,
        DoctorInput,
        ConfigShowInput,
        ConfigGetInput,
        ConfigExplainInput,
        ConfigValidateInput,
        ConfigPathsInput,
        ConfigMigrateInput,
        SchemaListInput,
        SchemaShowInput,
        SchemaDumpInput,
        ReportInput,
        VersionInput,
        StatusInput,
        NextInput,
        SliceListInput,
        SliceShowInput,
        SliceExplainInput,
        SliceNewInput,
        SessionListInput,
        BudgetInput,
        QuotaInput,
        RecoverInput,
        SpecialistListInput,
        SpecialistShowInput,
        SpecialistHireInput,
        ProofShowInput,
        EvidenceFileInput,
        BriefNewInput,
        BriefLintInput,
        BriefShowInput,
        BriefCommitInput,
        LanePlanInput,
        LaneSetupInput,
        LaneCommitInput,
        LaneReportInput,
        LaneShowInput,
        LaneListInput,
        LaneCleanInput,
        GateRunInput,
        GateWaitInput,
        GateLastInput,
        GateInstallInput,
        GateCheckInput,
        AcceptInput,
        ReviewPacketInput,
        ReviewRecordInput,
        ReviewDecideInput,
        ReviewCheckInput,
        ReviewShowInput,
        MergePlanInput,
        MergeStageInput,
        MergeFinishInput,
        MergeAbortInput,
        PushInput,
        AskAddInput,
        AskListInput,
        AskAnswerInput,
        AskReleaseInput,
        AskBoardInput,
        DecisionAddInput,
        DecisionListInput,
        OwnerStateInput,
        HoldInput,
        GoInput,
        SignoffInput,
        AllowProtectedInput,
        BaselineAcceptInput,
        AttestPrivateInput,
        RequestInput,
        CancelInput,
        CharterOpenInput,
        MachineInput,
        QueueNoteInput,
        QueueShowInput,
        MeasureCostInput,
        MeasureTimelineInput,
        MeasureContextInput,
        MeasureForksInput,
        WorkflowRenderInput,
        // ledger, locale
        Source,
        LedgerLine,
        EngineStarted,
        EngineStopped,
        StepStarted,
        StepEnded,
        StepWaiting,
        SessionRole,
        LaneStarted,
        LaneReported,
        LaneStalled,
        CommitEvent,
        GateEvent,
        ReviewRecorded,
        FindingDecided,
        AcceptanceRunEvent,
        MergedEvent,
        MergeRefused,
        PushedEvent,
        AskAdded,
        CharterOpened,
        EngineCommitted,
        RequestPlanned,
        RequestAnswered,
        UserPromptProvenance,
        TtyProvenance,
        CockpitKeyProvenance,
        AppProvenance,
        OwnerAct,
        CutEvent,
        RecoveredEvent,
        CostEvent,
        TxnEvent,
        Locale,
        // measure, meta
        ModelUsage,
        AgentCost,
        CostReport,
        Wait,
        Timeline,
        ContextRun,
        InitContext,
        ForkLeaf,
        ForkReport,
        ConfigShow,
        ConfigGet,
        ConfigValidate,
        ConfigPaths,
        ConfigMigrate,
        SchemaList,
        SchemaShow,
        SchemaDump,
        ReportOutput,
        VersionOutput,
        HelpOutput,
        CompletionsOutput,
        // owner, report, review, rules, session
        QuestionOption,
        Question,
        NewQuestion,
        DecisionEntry,
        StatusEntry,
        AskAdd,
        AskList,
        AskAnswer,
        AskRelease,
        AskBoard,
        DecisionAdd,
        DecisionList,
        OwnerActOutput,
        CharterOpenOutput,
        // proof
        Exam,
        ExamItem,
        ExamThreshold,
        ThresholdFrom,
        ExamClass,
        ExamRegression,
        ExamNightly,
        Rubric,
        RubricItem,
        Mutants,
        MutantSpec,
        Debt,
        DebtEntry,
        GoldenEnv,
        Receipt,
        ReceiptItem,
        EvidenceManifest,
        EvidenceFile,
        ProofVariation,
        Fingerprint,
        FingerprintLine,
        KillTable,
        KillRow,
        MutantDraw,
        QueueNote,
        QueueShow,
        LaneReport,
        LaneReportOutput,
        LaneShow,
        Review,
        ReviewFix,
        ItemVerdict,
        LensScore,
        Finding,
        Decision,
        ReviewRecordOutput,
        ReviewDecideOutput,
        ReviewCheckRow,
        ReviewCheck,
        ReviewShow,
        Rule,
        RulesFile,
        SessionInfo,
        SubagentInfo,
        SessionList,
        FeedSession,
        FeedItem,
        SessionFeed,
        // state
        SliceRow,
        SliceList,
        EvidenceItem,
        SliceDetail,
        StageExplain,
        SliceNewOutput,
        Integration,
        HoldState,
        HeldSpecialist,
        RunningItem,
        ReadySets,
        OwnerSummary,
        BudgetSummary,
        ActionDo,
        NextAction,
        NextOutput,
        WaitingSlice,
        StatusCard,
        LaneInfo,
        LaneList,
        StatusSnapshot,
        DueProof,
        MachineCard,
        MachineJob,
        GateState,
        ProtectedRequest,
        OwnerRequest,
        RequestQuote,
        RebaselineRequest,
        RemeasureRequest,
        RemeasureCapture,
        OwnerState,
        RecoverOutput,
        SpecialistRow,
        SpecialistList,
        SpecialistDetail,
        ProofShow,
        ProofShowReceipt,
        ProofShowItem,
        ProofShowGolden,
        EvidenceFileOutput,
        // engine
        EngineLock,
        EngineState,
        PausedSpecialist,
        ConfirmedContract,
        MachineWait,
        StepAgent,
        StepJob,
        StepProof,
        StepCost,
        StepRecord,
        EngineStepItem,
        EngineSummary,
        EngineStatus,
        SpecialistLabel,
        WaitingStep,
        EngineStartOutput,
        EngineStopOutput,
        PlanEntry,
        EnginePlan,
    ]
    .into_iter()
    .collect();

    // Every public struct of the crate is in the list above (Secret is deliberately not serialisable).
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut declared = BTreeSet::new();
    for entry in std::fs::read_dir(src).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        let mut in_empty_inputs = false;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("pub struct ") {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                declared.insert(name);
            }
            if line.starts_with("empty_input!(") {
                in_empty_inputs = true;
            } else if in_empty_inputs && line.starts_with(");") {
                in_empty_inputs = false;
            } else if in_empty_inputs && !line.trim_start().starts_with("///") {
                declared.insert(line.trim().trim_end_matches(',').to_string());
            }
        }
    }
    declared.remove("Secret");
    let missing: Vec<_> = declared.iter().filter(|d| !tested.contains(d.as_str())).collect();
    assert!(missing.is_empty(), "structs without a round-trip test: {missing:?}");
}

#[test]
fn documented_examples_round_trip() {
    // architecture §6.1
    let success = json!({"contract":"caster/1","op":"slice.list","data_contract":"caster.slice.list/1","ok":true,
        "data":{"rows":[]},"warnings":[{"code":"W_STALE_WORKTREE","message":"2 merged worktrees"}],
        "meta":{"version":"0.1.0","project":"acme-api","elapsed_ms":38}});
    let error = json!({"code":"GATE_FAILED","category":"gate","message":"verify failed at step 2 (exit 101)",
        "retryable":false,"remediation":{"action":"run","command":"caster gate run --explain"},"recovery":null});
    let failure = json!({"contract":"caster/1","op":"gate.run","data_contract":"caster.gate.run/1","ok":false,
        "error":error,"warnings":[],"meta":{"version":"0.1.0","project":null,"elapsed_ms":5}});
    // architecture §6.4
    let card = json!({"project":"acme-api","at":"2026-11-01T14:02:11Z",
        "integration":{"branch":"main","head":"4be1c07","ahead":2,"behind":0,"dirty":0},
        "hold":{"active":false,"since":null,"reason":null},
        "running":[{"id":"G2-S3","kind":"agent","agent_id":"a3f9c2e1b07d44a51","age_min":74,"state":"working","stalled":false}],
        "ready":{"brief":["G3-S1"],"launch":["G2-S4"],"review":["G2-S1"],"decide":["G1-S5"],"merge":["G1-S4"],"push":1},
        "owner":{"open_questions":2,"gates_waiting":["milestone-1"],"needs_owner":true},
        "budget":{"window_used_pct":41,"pace":"on","verdict":"go","resets_in_min":132},
        "next":[{"rank":1,"kind":"merge","id":"G1-S4","why":"reviewed, 3/3 decided",
            "do":{"agent":"caster:merger","prompt":"Merge G1-S4: caster merge stage G1-S4, apply FIX items, caster merge finish G1-S4."}}],
        "warnings":["2 merged worktrees not cleaned"]});
    let next = json!({"verdict":"slow","actions":[{"rank":1,"kind":"launch","id":"G2-S7","why":"budget slow",
        "do":{"agent":"caster:lane"},"est_window_pct":3.5}]});
    // architecture §6.5
    let ledger = json!({"v":1,"ts":"2026-11-01T14:02:11Z","src":{"hook":"SubagentStop","session_id":"s-1","agent_id":"a3f9"},
        "kind":"lane.reported","id":"G1-S2","report":{"sha":"9c1e2d4","accepted":"yes","changed":["src/x.rs"],
        "numbers":["p95 41 ms"],"deviations":[],"open":[]}});
    let act = json!({"v":1,"ts":"2026-11-01T14:05:00Z","src":{"cli":"hold","role":"owner"},"kind":"owner.act",
        "act":"hold","reason":"quiet window","provenance":{"tty":{"user":"owner"}}});
    let signoff = json!({"v":1,"ts":"2026-11-01T14:06:00Z","src":{"hook":"UserPromptSubmit","session_id":"s-2"},
        "kind":"owner.act","act":"signoff","gate":"milestone-1",
        "provenance":{"user_prompt":{"session_id":"s-2","prompt_sha":"ab12"}}});
    let key = json!({"v":1,"ts":"2026-11-01T14:07:00Z","src":{"cockpit":true},"kind":"owner.act","act":"hold",
        "provenance":{"cockpit_key":{}}});
    // architecture §6.6
    let review = json!({"id":"G1-S2","sha":"9c1e2d4","reviewer":"sonnet","lenses":[{"name":"correctness","score":8}],
        "verdict":"merge_with_fixes","confirmed":"the parser handles empty input",
        "findings":[{"n":1,"severity":"MUST","lens":"tests","file":"src/x.rs","line":42,"summary":"s","evidence":"e",
            "failure_scenario":"f","fix":"x","decision":null}],"also":[]});

    fn same<T: Serialize + DeserializeOwned>(v: &Value) {
        let parsed: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{v}: {e}"));
        assert_eq!(&serde_json::to_value(&parsed).unwrap(), v);
    }
    same::<Envelope>(&success);
    same::<CasterError>(&error);
    same::<Envelope>(&failure);
    same::<state::StatusCard>(&card);
    same::<state::NextOutput>(&next);
    same::<ledger::LedgerLine>(&ledger);
    same::<ledger::LedgerLine>(&act);
    same::<ledger::LedgerLine>(&signoff);
    same::<ledger::LedgerLine>(&key);
    same::<review::Review>(&review);

    let line: ledger::LedgerLine = serde_json::from_value(ledger).unwrap();
    match &line.event {
        ledger::Event::LaneReported(r) => {
            assert_eq!(r.id, "G1-S2");
            assert_eq!(r.report.accepted, report::Accepted::Yes);
        }
        other => panic!("unexpected event {other:?}"),
    }
}

/// An owner act from the desktop app (app.md §3.10, §4.2): provenance `{app:{}}` and source `{app:true}` round-trip
/// as written, and a reader that does not know the `app` variant fails on that line only (`Ledger::read_from` then
/// skips it), while it still reads the other provenances.
#[test]
fn owner_act_app_provenance_roundtrip() {
    let line = json!({"v":1,"ts":"2026-11-15T10:00:00Z","src":{"app":true},"kind":"owner.act","act":"hold",
        "reason":"lunch","provenance":{"app":{}}});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&parsed).unwrap(),
        line,
        "the line round-trips as written"
    );
    assert_eq!(parsed.src, ledger::Source::app());
    assert_eq!(parsed.src.app, Some(true));
    match &parsed.event {
        ledger::Event::OwnerAct(a) => {
            assert_eq!(a.act, ledger::ActKind::Hold);
            assert_eq!(
                a.provenance,
                Some(ledger::Provenance::App(ledger::AppProvenance::default()))
            );
        }
        other => panic!("unexpected event {other:?}"),
    }

    // Built in code, it serialises to the documented shape.
    let mut act = ledger::OwnerAct::default();
    act.act = ledger::ActKind::Answer;
    act.question = Some(3);
    act.answer = Some("b".into());
    act.provenance = Some(ledger::Provenance::App(ledger::AppProvenance::default()));
    let built = ledger::LedgerLine::new(
        "2026-11-15T10:01:00Z".parse().unwrap(),
        ledger::Source::app(),
        ledger::Event::OwnerAct(act),
    );
    let v = serde_json::to_value(&built).unwrap();
    assert_eq!(v["provenance"], json!({"app": {}}));
    assert_eq!(v["src"], json!({"app": true}));
    assert_eq!(round_trip(&built), built);

    // The ledger schema accepts both.
    let lv = jsonschema::validator_for(schema::schema("caster.ledger/1").unwrap().as_value()).unwrap();
    assert!(lv.is_valid(&line), "the ledger schema accepts an app act");
    assert!(lv.is_valid(&v));

    // A reader built before the variant knows only user_prompt, tty and cockpit_key: the app line fails for it alone.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    #[allow(dead_code)]
    enum OldProvenance {
        UserPrompt(Value),
        Tty(Value),
        CockpitKey(Value),
    }
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct OldAct {
        provenance: Option<OldProvenance>,
    }
    assert!(
        serde_json::from_value::<OldAct>(line).is_err(),
        "an old reader cannot parse the app line"
    );
    assert!(
        serde_json::from_value::<OldAct>(json!({"provenance":{"tty":{"user":"owner"}}})).is_ok(),
        "and still reads the others"
    );
}

/// `merge.refused` (app.md §3.10) is a ledger kind of its own, and the owner contracts carry protected requests;
/// empty lists stay out of the JSON, so earlier readers and snapshots see the same shape.
#[test]
fn merge_refused_and_protected_requests_round_trip() {
    let line = json!({"v":1,"ts":"2026-11-15T10:00:00Z","src":{"cli":"merge.stage","role":"merger"},
        "kind":"merge.refused","id":"G1-S2","code":"PROTECTED_PATH_TOUCHED","paths":["caster.toml"]});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "merge.refused");
    match &parsed.event {
        ledger::Event::MergeRefused(r) => {
            assert_eq!(r.id, "G1-S2");
            assert_eq!(r.code, "PROTECTED_PATH_TOUCHED");
            assert_eq!(r.paths, vec!["caster.toml".to_string()]);
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert_eq!(serde_json::to_value(&parsed).unwrap(), line);
    let lv = jsonschema::validator_for(schema::schema("caster.ledger/1").unwrap().as_value()).unwrap();
    assert!(lv.is_valid(&line));
    // Specialists §9.3: a refusal names the commit refused; a line without one reads as empty and writes none.
    match &parsed.event {
        ledger::Event::MergeRefused(r) => assert_eq!(r.sha, ""),
        other => panic!("unexpected event {other:?}"),
    }
    let mut with_sha = line.clone();
    with_sha["sha"] = json!("0a1b2c3d4e5f60718293a4b5c6d7e8f901234567");
    let parsed: ledger::LedgerLine = serde_json::from_value(with_sha.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), with_sha);
    assert!(lv.is_valid(&with_sha));

    let empty = serde_json::to_value(state::OwnerState::default()).unwrap();
    assert!(empty.get("protected").is_none(), "{empty}");
    let summary = serde_json::to_value(state::OwnerSummary::default()).unwrap();
    assert!(summary.get("protected_waiting").is_none(), "{summary}");

    let mut req = state::ProtectedRequest::default();
    req.id = "G1-S2".into();
    req.paths = vec!["caster.toml".into()];
    req.at = "2026-11-15T10:00:00Z".parse().unwrap();
    req.code = "PROTECTED_PATH_TOUCHED".into();
    let mut owner = state::OwnerState::default();
    owner.protected = vec![req];
    let v = serde_json::to_value(&owner).unwrap();
    assert_eq!(
        v["protected"],
        json!([{"id":"G1-S2","paths":["caster.toml"],"at":"2026-11-15T10:00:00Z","code":"PROTECTED_PATH_TOUCHED"}])
    );
    assert_eq!(round_trip(&owner), owner);
    let ov = jsonschema::validator_for(schema::schema("caster.owner.state/1").unwrap().as_value()).unwrap();
    assert!(ov.is_valid(&v));
    // The refused commit rides on the request; the Allow binding it, with its loosenings, on the act.
    owner.protected[0].sha = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567".into();
    let mut act = ledger::OwnerAct::default();
    act.act = ledger::ActKind::AllowProtected;
    act.id = Some("G1-S2".into());
    act.sha = Some(owner.protected[0].sha.clone());
    act.loosen = vec!["exam.capture.threshold=0.08".into()];
    owner.recent = vec![act];
    let v = serde_json::to_value(&owner).unwrap();
    assert_eq!(
        v["protected"][0]["sha"],
        json!("0a1b2c3d4e5f60718293a4b5c6d7e8f901234567")
    );
    assert_eq!(v["recent"][0]["sha"], v["protected"][0]["sha"]);
    assert_eq!(v["recent"][0]["loosen"], json!(["exam.capture.threshold=0.08"]));
    assert_eq!(round_trip(&owner), owner);
    assert!(ov.is_valid(&v));

    let mut card = state::StatusCard::default();
    card.owner.protected_waiting = vec!["G1-S2".into()];
    card.owner.needs_owner = true;
    let cv = serde_json::to_value(&card).unwrap();
    assert_eq!(cv["owner"]["protected_waiting"], json!(["G1-S2"]));
    let sv = jsonschema::validator_for(schema::schema("caster.status.card/1").unwrap().as_value()).unwrap();
    assert!(sv.is_valid(&cv));
    assert_eq!(round_trip(&card), card);
}

/// The session feed contract (app.md §7 D3) reads its documented shape and validates against its own schema; D4
/// produces it.
#[test]
fn session_feed_reads_its_documented_shape() {
    let feed = json!({"session":{"short_id":"a3f9c2","name":"main","state":"running","live":true,"busy":true,
        "needs":"","model":"opus","context":82000},
        "items":[{"seq":1,"when":"2026-11-15T13:58:00Z","kind":"you","text":"Merge G1-S4."},
                 {"seq":2,"when":"2026-11-15T13:59:00Z","kind":"said","text":"**3 findings**"},
                 {"seq":3,"when":null,"kind":"tool","text":"Bash: git status"},
                 {"seq":4,"when":null,"kind":"notice","text":"lane G2-S3 reported"},
                 {"seq":5,"when":null,"kind":"turn_end","text":"2m14s"},
                 {"seq":6,"when":null,"kind":"error","text":"usage limit reached"}],
        "recap":null,"truncated":true});
    let parsed: session::SessionFeed = serde_json::from_value(feed.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), feed);
    let kinds: Vec<session::FeedKind> = parsed.items.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        [
            session::FeedKind::You,
            session::FeedKind::Said,
            session::FeedKind::Tool,
            session::FeedKind::Notice,
            session::FeedKind::TurnEnd,
            session::FeedKind::Error,
        ]
    );
    assert_eq!(parsed.session.context, Some(82_000));
    assert!(parsed.truncated);
    assert_eq!(session::SESSION_FEED_CONTRACT, "caster.session.feed/1");
    let schema = schema::output_schema::<session::SessionFeed>();
    let v = jsonschema::validator_for(schema.as_value()).unwrap();
    assert!(v.is_valid(&feed));
    assert!(!v.is_valid(&json!({"items":[{"kind":"shout"}]})));
    // The catalog serves it under the contract's name (D3b), and its schema checks the same shapes.
    let served = schema::schema(session::SESSION_FEED_CONTRACT).expect("caster.session.feed/1 is in the catalog");
    let sv = jsonschema::validator_for(served.as_value()).unwrap();
    assert!(sv.is_valid(&feed));
    assert!(!sv.is_valid(&json!({"items":[{"kind":"shout"}]})));
}

#[test]
fn ledger_reads_unknown_and_kindless_lines_leniently() {
    let unknown: ledger::LedgerLine =
        serde_json::from_str(r#"{"v":2,"ts":"2026-11-01T00:00:00Z","src":{},"kind":"future.thing","x":1}"#).unwrap();
    assert_eq!(unknown.event, ledger::Event::Other);
    assert_eq!(unknown.v, 2);
    let kindless: ledger::LedgerLine = serde_json::from_str(r#"{"v":1}"#).unwrap();
    assert_eq!(kindless.event, ledger::Event::Other);
    assert!(serde_json::from_str::<ledger::LedgerLine>(r#"{"kind":"lane.reported","report":5}"#).is_err());
    let line = ledger::LedgerLine::new(chrono::Utc::now(), ledger::Source::cli("go", ledger::Role::Owner), {
        let mut act = ledger::OwnerAct::default();
        act.act = ledger::ActKind::Go;
        ledger::Event::OwnerAct(act)
    });
    assert_eq!(round_trip(&line).event.kind(), "owner.act");
}

#[test]
fn hook_output_has_the_claude_code_shape() {
    assert_eq!(serde_json::to_value(hook::HookOutput::default()).unwrap(), json!({}));
    let deny: hook::HookOutput = hook::PreToolUseOutput::deny("R-GIT-01: raw push. Use: caster push").into();
    assert_eq!(
        serde_json::to_value(&deny).unwrap(),
        json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny",
            "permissionDecisionReason":"R-GIT-01: raw push. Use: caster push"}})
    );
    assert_eq!(
        serde_json::to_value(hook::HookOutput::block("malformed report")).unwrap(),
        json!({"decision":"block","reason":"malformed report"})
    );
    let input: hook::HookInput = serde_json::from_value(json!({"session_id":"s","hook_event_name":"PreToolUse",
        "tool_name":"Bash","tool_input":{"command":"git status"},"future_field":[1,2]}))
    .unwrap();
    assert_eq!(input.tool_name.as_deref(), Some("Bash"));
    assert_eq!(input.extra.get("future_field"), Some(&json!([1, 2])));
    for e in hook::HookEvent::ALL {
        assert_eq!(hook::HookEvent::from_handler(e.handler()), Some(*e));
    }
}

/// The §4.1 block of the architecture, with the preset values of `gate.verify` and `gate.fast`.
const PROJECT_TOML: &str = r#"
schema = 1

[project]
id = "acme-api"
name = "Acme API"
owner_language = "en"
milestone = ""

[git]
remote = "origin"
remote_url = ''
require_private = "verify"
integration_branch = "main"
integration_worktree = ""
protected = ["main", "release/*"]
push_refs = ["main"]
hooks_path = ".caster/hooks"
hooks_chain = []
lane_branch_globs = [{ glob = "worktree-agent-*", kind = "agent" }, { glob = "worktree-wf_*", kind = "workflow" },
  { glob = "lane/*", kind = "agent" }]

[guard]
protected_paths = ["caster.toml", ".caster/**", ".claude/settings*.json", ".claude-plugin/**",
  ".github/workflows/**", ".gitattributes", ".gitmodules", "AGENTS.md", "CLAUDE.md",
  "{paths.briefs}/**", "{paths.plan}", "{paths.status}", "{paths.decisions}", "{paths.reviews}/**",
  "specialists/*/canon/**", "specialists/*/proof/**", "tools/proof/**"]

[ids]
track = "[A-Z]+[0-9]+"
step = "[A-Z][A-Z0-9]*"
separator = "-"
step_required = false
review_key = "{id|lower}"
legacy_studies = false

[commits]
brief = "Brief {ids}: {summary}"
lane = "{id}: {summary}"
merge = "{id} merged ({executor} {sha7}): {summary}"
plan = "Plan {track}: {summary}"
owner = "Owner {date}: {summary}"
legacy_direct = true

[paths]
briefs = "docs/process/briefs"
plan = "docs/process/plan.toml"
status = "docs/process/STATUS.md"
decisions = "docs/process/DECISIONS.md"
reviews = "docs/process/reviews"
methodology = "docs/process/methodology.md"
pipeline_log = "docs/process/pipeline_log.md"
questions = "@ops/questions.md"
scratch = "build/{id}"

[gate]
verify = "cargo test --workspace"
fast = "cargo fmt --check"
fast_paths = ["**/*.md", "docs/**"]
timeout_min = 30
detach_after_min = 8

[lane]
setup = []
link_dirs = []
copy_dirs = []
report_max_lines = 10
stall_min = 20
max_parallel = 4

[brief]
max_words = 400
sections = ["Goal", "Inputs", "Behaviours", "Code map", "Acceptance", "Out of scope", "Coordination", "Stop rule", "Effort"]
require_entry_point_test = true

[review]
lenses = ["correctness", "tests", "architecture", "blast radius", "security", "docs/scope"]
scale = 10
max_findings = 12
commit_rendered = true
test_commands = []

[merge]
regen = ""
rerun_acceptance = true

[roles]
orchestrator = { model = "opus", effort = "high" }
lane = { model = "opus", effort = "high" }
fixer = { model = "opus", effort = "medium" }
reviewer = { model = "sonnet" }
brief_writer = { model = "sonnet" }
merger = { model = "sonnet", escalate = "opus" }
scribe = { model = "haiku" }
digest = { model = "haiku" }

[owner]
go_words = []
hold_words = []
hold_blocks = ["lane", "brief-writer"]
request_grace_s = 60
quote_hold_over = 15
vocative = false
away_after_days = 3

[orchestrator]
context_guard = "deny"
max_read_lines = 200
snapshot_max_age_min = 10

[engine]
max_agents = 2
worktrees = "../{project}-lanes"
claude_auth = "subscription"
cargo_jobs = 2

[policy]
deny_bash = []
secret_paths = []
"#;

#[test]
fn project_config_defaults_match_the_architecture() {
    let parsed: config::ProjectConfig = toml::from_str(PROJECT_TOML).unwrap();
    let mut expected = config::ProjectConfig::default();
    expected.project.id = "acme-api".into();
    expected.project.name = "Acme API".into();
    expected.gate.verify = config::GateVerify::Command("cargo test --workspace".into());
    expected.gate.fast = "cargo fmt --check".into();
    assert_eq!(parsed, expected);

    let minimal: config::ProjectConfig =
        toml::from_str("schema = 1\n[project]\nid = \"x\"\n[gate]\nverify = \"make test\"\n").unwrap();
    assert_eq!(minimal.git, config::GitSection::default());
    assert_eq!(minimal.gate.verify.steps(), ["make test"]);
    assert_eq!(
        (minimal.roles.lane.max_turns, minimal.roles.lane.timeout_min),
        (200, 120)
    );
    assert_eq!(
        (minimal.roles.reviewer.max_turns, minimal.roles.reviewer.timeout_min),
        (60, 30)
    );

    let toml_text = toml::to_string(&expected).unwrap();
    assert_eq!(toml::from_str::<config::ProjectConfig>(&toml_text).unwrap(), expected);
}

/// The exam (`caster.exam/1`, docs/design/specialists.md §3.3): every key may be omitted, the design's example reads
/// as written, a key no struct knows is refused at every level (a typo never drops a constraint), a `severity` is
/// read whatever its value (for the lint to refuse by name) and its schema refuses it, and the exam round-trips
/// through JSON and TOML.
#[test]
fn exam_round_trips_with_defaults() {
    use caster_contracts::proof::*;
    let text = r#"
[items."alpha.capture"]
kind        = "producer"
tier        = "baseline"
label       = "the capture equals the reference"
instrument  = "tools/proof/capture.py"
uses        = ["tools/proof/capture.py", "tools/proof/lib/**"]
args        = "--scene {scene} --out {out}"
scenes      = ["one", "two"]
lease       = "display"
affected_by = ["src/alpha/**"]
threshold   = { mean_max = { value = 0.06, direction = "lower_is_tighter", noise_floor = "ALP0-S3@3f2a91c0" } }

[items."alpha.measure"]
kind           = "judge"
tier           = "metric"
from           = "alpha.capture"
inputs         = ["specialists/alpha/proof/data/levels.toml"]
threshold      = { delta = { min = 0.5, max = 2.0 } }
threshold_from = { path = "shared/limits.toml", key = "alpha.delta" }

[classes.core]
required     = ["alpha.capture", "alpha.measure"]
fail_to_pass = ["alpha.measure"]

[regression]
items      = ["alpha.capture"]
args       = { scene = ["one"] }
budget_min = 10

[nightly]
items = ["alpha.soak"]
"#;
    let exam: Exam = toml::from_str(text).unwrap();
    let capture = &exam.items["alpha.capture"];
    assert_eq!(capture.kind, Some(ExamItemKind::Producer));
    assert_eq!(capture.tier, Some(ExamTier::Baseline));
    assert_eq!(capture.lease, Some(ExamLease::Display));
    let t = &capture.threshold["mean_max"];
    assert_eq!(
        (t.value, t.direction, t.noise_floor.as_deref()),
        (
            Some(0.06),
            Some(ThresholdDirection::LowerIsTighter),
            Some("ALP0-S3@3f2a91c0")
        )
    );
    let measure = &exam.items["alpha.measure"];
    assert_eq!(
        (measure.kind, measure.from.as_str()),
        (Some(ExamItemKind::Judge), "alpha.capture")
    );
    assert_eq!(
        (measure.threshold["delta"].min, measure.threshold["delta"].max),
        (Some(0.5), Some(2.0))
    );
    assert_eq!(
        measure.threshold_from.as_ref().map(|f| f.key.as_str()),
        Some("alpha.delta")
    );
    assert_eq!(exam.classes["core"].fail_to_pass, ["alpha.measure"]);
    assert_eq!(
        (exam.regression.args["scene"].clone(), exam.regression.budget_min),
        (vec!["one".to_string()], 10)
    );
    assert_eq!(exam.nightly.items, ["alpha.soak"]);
    assert_eq!(round_trip(&exam), exam);
    let back: Exam = toml::from_str(&toml::to_string(&exam).unwrap()).unwrap();
    assert_eq!(back, exam);

    // Defaults: an empty item and an empty exam.
    let empty: Exam = toml::from_str(
        "[items.\"alpha.x\"]
",
    )
    .unwrap();
    assert_eq!(empty.items["alpha.x"], ExamItem::default());
    assert_eq!(toml::from_str::<Exam>("").unwrap(), Exam::default());
    assert!(ExamItem::default().kind.is_none() && ExamItem::default().threshold.is_empty());

    // An unknown key is refused at every level, and an unknown value of an enum.
    for bad in [
        "schema = 1
",
        "[items.\"alpha.x\"]
treshold = {}
",
        "[items.\"alpha.x\"]
threshold = { m = { value = 1.0, direktion = \"lower_is_tighter\" } }
",
        "[items.\"alpha.x\"]
threshold_from = { path = \"a\", key = \"b\", at = \"c\" }
",
        "[classes.core]
required = []
optional = []
",
        "[regression]
budget = 1
",
        "[nightly]
item = []
",
        "[items.\"alpha.x\"]
tier = \"owner\"
",
        "[items.\"alpha.x\"]
lease = \"night\"
",
    ] {
        assert!(toml::from_str::<Exam>(bad).is_err(), "{bad}");
    }

    // A severity is read whatever its value, never written back when absent, and absent from the schema.
    for v in ["\"should\"", "2", "{ level = \"nice\" }"] {
        let e: Exam = toml::from_str(&format!(
            "[items.\"alpha.x\"]
severity = {v}
"
        ))
        .unwrap();
        assert!(e.items["alpha.x"].severity.is_some(), "{v}");
    }
    assert!(
        !serde_json::to_string(&ExamItem::default())
            .unwrap()
            .contains("severity")
    );
    let schema = schema::schema("caster.exam/1").expect("the exam's schema");
    let item = &schema.as_value()["$defs"]["ExamItem"];
    assert!(item["properties"].get("severity").is_none(), "{item}");
    assert_eq!(item["additionalProperties"], json!(false));
    let v = jsonschema::validator_for(schema.as_value()).unwrap();
    assert!(v.is_valid(&serde_json::to_value(&exam).unwrap()));
    assert!(!v.is_valid(&json!({"items": {"alpha.x": {"severity": "should"}}})));
}

/// `[specialists.<id>]` and `[proof]` (docs/design/specialists.md §2, §3.1, §9.1): every key may be omitted, the
/// defaults are §2's, and the config round-trips through JSON and TOML. A default config needs only schema 1.
#[test]
fn specialist_config_round_trips_with_defaults() {
    let text = r#"
schema = 2

[proof]
instrument_paths = ["bench/judges/**"]

[specialists.alpha]
name = "Ana"
slices = ["DOC*"]
charter = "DOC0"
owns = ["docs/guide/**"]
produces = [{ path = "docs/guide/*.toml", to = ["beta"] }]
models = { reviewer = "opus" }

[specialists.alpha.classes]
voice = { taste = true, paths = ["docs/guide/**"] }
render = { sample = 0.25 }

[specialists.beta]
"#;
    let c: config::ProjectConfig = toml::from_str(text).unwrap();
    let alpha = &c.specialists["alpha"];
    assert_eq!((alpha.name.as_str(), alpha.charter.as_str()), ("Ana", "DOC0"));
    assert_eq!(alpha.produces[0].to, ["beta"]);
    assert_eq!(alpha.models["reviewer"], "opus");
    assert!(alpha.classes["voice"].taste);
    assert!((alpha.classes["voice"].sample - 1.0).abs() < f64::EPSILON);
    assert!((alpha.classes["render"].sample - 0.25).abs() < f64::EPSILON);
    assert!(alpha.classes["render"].paths.is_empty());
    assert_eq!(c.specialists["beta"], config::SpecialistSection::default());
    let beta = &c.specialists["beta"];
    assert_eq!((beta.max_parallel, beta.paused), (1, false));
    assert!(beta.owns.is_empty() && beta.classes.is_empty() && beta.models.is_empty());
    let proof = config::ProofSection::default();
    assert_eq!(
        (
            proof.night.as_str(),
            proof.evidence_cap_mb,
            proof.evidence_keep_days,
            proof.max_jobs
        ),
        ("", 64, 90, 1)
    );
    assert!(proof.instrument_paths.is_empty());
    assert_eq!(c.proof.instrument_paths, ["bench/judges/**"]);
    assert_eq!(c.proof.max_jobs, 1);
    let owner = config::OwnerSection::default();
    assert_eq!(
        (
            owner.request_grace_s,
            owner.quote_hold_over,
            owner.vocative,
            owner.away_after_days
        ),
        (60, 15, false, 3)
    );

    round_trip(&c);
    let toml_text = toml::to_string(&c).unwrap();
    assert_eq!(toml::from_str::<config::ProjectConfig>(&toml_text).unwrap(), c);

    assert_eq!(config::ProjectConfig::default().schema_needed(), config::CONFIG_SCHEMA);
    assert_eq!(c.schema_needed(), config::SPECIALISTS_SCHEMA);
    let mut only_proof = config::ProjectConfig::default();
    only_proof.proof.max_jobs = 2;
    assert_eq!(only_proof.schema_needed(), 2);
    assert_eq!(config::CONFIG_SCHEMA_MAX, 2);
}

#[test]
fn token_usage_reads_every_spelling() {
    use economy::TokenUsage;
    let read = |v: Value| TokenUsage::from_value(&v);
    assert_eq!(
        read(
            json!({"input_tokens": 100, "output_tokens": 20, "cache_read_input_tokens": 40,
                    "cache_creation_input_tokens": 7})
        ),
        Some(TokenUsage::new(100, 7, 40, 20))
    );
    assert_eq!(
        read(json!({"prompt_tokens": 100, "completion_tokens": 5, "prompt_tokens_details": {"cached_tokens": 30}})),
        Some(TokenUsage::new(70, 0, 30, 5))
    );
    assert_eq!(
        read(json!({"input_tokens": 50, "cached_input_tokens": 60, "output_tokens": 1})),
        Some(TokenUsage::new(0, 0, 60, 1))
    );
    assert_eq!(read(json!({"cache_read_input_tokens": 9})), None);
}

#[test]
fn partial_roles_table_keeps_the_other_roles_defaults() {
    let base = "schema = 1\n[project]\nid = \"x\"\n[gate]\nverify = \"make test\"\n";
    let parse = |roles: &str| -> config::RolesSection {
        toml::from_str::<config::ProjectConfig>(&format!("{base}{roles}"))
            .unwrap()
            .roles
    };
    let defaults = config::RolesSection::default();

    let roles = parse("[roles.reviewer]\nmodel = \"haiku\"\n");
    let mut expected = defaults.clone();
    expected.reviewer.model = "haiku".into();
    assert_eq!(roles, expected, "only the reviewer's model changes");
    assert_eq!(
        (roles.lane.model.as_str(), roles.lane.effort.as_deref()),
        ("opus", Some("high"))
    );
    assert_eq!((roles.lane.max_turns, roles.lane.timeout_min), (200, 120));
    assert_eq!(roles.merger.escalate.as_deref(), Some("opus"));

    // A role table without `model` keeps the default model, effort and escalation; omitted limits keep theirs.
    let roles = parse("[roles.lane]\nmax_turns = 300\n[roles.merger]\ntimeout_min = 45\n");
    assert_eq!(
        (roles.lane.model.as_str(), roles.lane.effort.as_deref()),
        ("opus", Some("high"))
    );
    assert_eq!((roles.lane.max_turns, roles.lane.timeout_min), (300, 120));
    assert_eq!(
        (roles.merger.model.as_str(), roles.merger.escalate.as_deref()),
        ("sonnet", Some("opus"))
    );
    assert_eq!((roles.merger.max_turns, roles.merger.timeout_min), (60, 45));
    assert_eq!(roles.reviewer, defaults.reviewer);

    // A table naming a model takes only the effort it gives.
    let roles = parse("[roles.fixer]\nmodel = \"sonnet\"\n");
    assert_eq!(
        (roles.fixer.model.as_str(), roles.fixer.effort.as_deref()),
        ("sonnet", None)
    );
    // The fixer's limits are an engine fix step's (E3): it merges, fixes and passes the gate.
    assert_eq!((roles.fixer.max_turns, roles.fixer.timeout_min), (120, 60));
    // The engine's planner and decider are sonnet roles by default, each configurable alone.
    assert_eq!(
        (defaults.planner.model.as_str(), defaults.decider.model.as_str()),
        ("sonnet", "sonnet")
    );
    let roles = parse("[roles.decider]\nmodel = \"opus\"\n");
    assert_eq!(
        (roles.decider.model.as_str(), roles.planner.model.as_str()),
        ("opus", "sonnet")
    );
}

#[test]
fn project_config_examples_parse() {
    let text = r#"
[[owner_gates]]
name = "release-1"
covers = ["G3-*"]

[[policy.deny_bash]]
pattern = '^\./scripts/load-test\b'
unless = '--quick'
reason = "Load tests run only in a quiet window."

[git]
require_private = false

[gate]
verify = ["cargo build", "cargo test"]
"#;
    let c: config::ProjectConfig = toml::from_str(text).unwrap();
    assert_eq!(c.owner_gates[0].covers, ["G3-*"]);
    assert_eq!(c.policy.deny_bash[0].unless.as_deref(), Some("--quick"));
    assert_eq!(c.git.require_private, config::RequirePrivate::Off);
    assert_eq!(c.gate.verify.steps(), ["cargo build", "cargo test"]);
    assert!(toml::from_str::<config::ProjectConfig>("[git]\nrequire_private = true\n").is_err());
    assert!(toml::from_str::<config::ProjectConfig>("[git]\nrequire_private = \"maybe\"\n").is_err());
    for (text, want) in [
        ("\"attest\"", config::RequirePrivate::Attest),
        ("\"verify\"", config::RequirePrivate::Verify),
    ] {
        let c: config::ProjectConfig = toml::from_str(&format!("[git]\nrequire_private = {text}\n")).unwrap();
        assert_eq!(c.git.require_private, want);
        assert_eq!(round_trip(&c).git.require_private, want);
    }
}

#[test]
fn user_config_defaults_match_the_architecture() {
    let text = r#"
schema = 1

[claude]
home = ""
cli = "claude"

[ops]
root = ""

[projects.acme-api]
repo = "C:/src/acme-api"
orchestrator = "auto"

   [budget.claude]
window = "5h"
window_share_of_week = 0.0
measured = ""

[cost_weights.default]
input = 1.0
cache_write = 1.25
cache_read = 0.1
output = 5.0

[quota]
claude = true
refresh_secs = 300
"#;
    let mut parsed: config::UserConfig = toml::from_str(text).unwrap();
    assert_eq!(parsed.projects["acme-api"].repo, "C:/src/acme-api");
    parsed.projects.clear();
    assert_eq!(parsed, config::UserConfig::default());
}

#[test]
fn schemas_cover_every_data_contract() {
    // The catalog of architecture §6.4, with the wildcards expanded by the command tree of §8.2.
    let catalog = [
        "init",
        "setup",
        "uninstall",
        "rollback",
        "adopt.commit",
        "doctor",
        "config.show",
        "config.get",
        "config.validate",
        "config.paths",
        "config.explain",
        "config.migrate",
        "status",
        "status.card",
        "next",
        "slice.list",
        "slice.show",
        "slice.explain",
        "budget",
        "quota",
        "session.list",
        "recover",
        "specialist.list",
        "specialist.show",
        "proof.show",
        "evidence.file",
        "brief.lint",
        "brief.show",
        "lane.plan",
        "lane.report",
        "lane.list",
        "lane.clean",
        "gate.run",
        "gate.last",
        "accept",
        "review.packet",
        "review.record",
        "review.check",
        "review.show",
        "merge.plan",
        "merge.stage",
        "merge.finish",
        "push",
        "ask.add",
        "ask.list",
        "ask.answer",
        "ask.release",
        "ask.board",
        "decision.add",
        "decision.list",
        "owner.state",
        "owner.act",
        "queue.note",
        "queue.show",
        "measure.cost",
        "measure.timeline",
        "measure.context",
        "measure.forks",
        "workflow.render",
    ];
    // The other data contracts of the command tree (§8.2), plus the review record.
    let tree_only = [
        "schema.list",
        "schema.show",
        "schema.dump",
        "report",
        "version",
        "help",
        "completions",
        "slice.new",
        "brief.new",
        "brief.commit",
        "lane.setup",
        "lane.commit",
        "lane.show",
        "gate.install",
        "review.decide",
        "merge.abort",
        // The owner's charter act (docs/design/specialists.md §9.3).
        "charter.open",
        // The owner's hire act (docs/design/specialists.md §6.1).
        "specialist.hire",
        "review",
        // A specialist's exam, read from `specialists/<id>/proof/exam.toml` (docs/design/specialists.md §3.3).
        "exam",
        // A proof step's receipt, the ledger line `proof.ran` (docs/design/specialists.md §7.3 step 9).
        "receipt",
        // The session feed (app.md §7 D3): no op serves it until D4.
        "session.feed",
        // The engine's ops (docs/design/engine.md §2).
        "engine.start",
        "engine.stop",
        "engine.status",
    ];
    let all = schemas();
    let names: Vec<&str> = all.iter().map(|(n, _)| *n).collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len(), "one schema per contract");
    for c in catalog.iter().chain(tree_only.iter()) {
        let name = format!("caster.{c}/1");
        assert_eq!(names.iter().filter(|n| **n == name).count(), 1, "{name}");
    }
    for extra in ["caster/1", "caster.error/1", "caster.ledger/1"] {
        assert!(unique.contains(extra), "{extra}");
    }
    assert_eq!(
        names.len(),
        catalog.len() + tree_only.len() + 3,
        "no contract outside the catalog"
    );
    for (name, schema) in &all {
        let v = schema.as_value();
        assert_eq!(v["$schema"], "https://json-schema.org/draft/2020-12/schema", "{name}");
        assert!(jsonschema::validator_for(v).is_ok(), "{name} is a valid schema");
    }
    assert!(schema::schema("caster.status.card/1").is_some());
    assert_eq!(schema::contract_names().count(), names.len());
}

#[test]
fn documented_shapes_validate_against_their_schemas() {
    let card = serde_json::to_value(state::StatusCard::default()).unwrap();
    let schema = schema::schema("caster.status.card/1").unwrap();
    let v = jsonschema::validator_for(schema.as_value()).unwrap();
    assert!(v.is_valid(&card));
    let bad = json!({"project": 5});
    assert!(!v.is_valid(&bad));

    let mut line = ledger::LedgerLine::default();
    let mut act = ledger::OwnerAct::default();
    act.provenance = Some(ledger::Provenance::CockpitKey(Default::default()));
    line.event = ledger::Event::OwnerAct(act);
    let ledger_schema = schema::schema("caster.ledger/1").unwrap();
    let lv = jsonschema::validator_for(ledger_schema.as_value()).unwrap();
    assert!(lv.is_valid(&serde_json::to_value(&line).unwrap()));
}

#[test]
fn old_ledger_lines_with_a_cockpit_source_still_parse() {
    let raw = json!({"v":1,"ts":"2026-11-01T14:07:00Z","src":{"cockpit":true},"kind":"owner.act","act":"hold",
        "provenance":{"cockpit_key":{}}});
    let line: ledger::LedgerLine = serde_json::from_value(raw).unwrap();
    assert_eq!(line.src.cockpit, Some(true));
    let ledger::Event::OwnerAct(act) = line.event else {
        panic!("an owner act")
    };
    assert!(matches!(act.provenance, Some(ledger::Provenance::CockpitKey(_))));
}

#[test]
fn old_ledger_lines_with_an_executor_run_still_parse() {
    let raw = json!({"v":1,"ts":"2026-11-01T14:07:00Z","src":{"cli":"run","role":"lane"},
        "kind":"executor.run","id":"G1-S1","executor":"kimi","pid":42});
    let line: ledger::LedgerLine = serde_json::from_value(raw).unwrap();
    assert_eq!(line.event, ledger::Event::Other);
    assert_eq!(line.src.role, Some(ledger::Role::Lane));

    let old_role = json!({"v":1,"ts":"2026-11-01T14:07:00Z","src":{"cli":"run","role":"executor"},
        "kind":"executor.run","id":"G1-S1"});
    assert!(serde_json::from_value::<ledger::LedgerLine>(old_role).is_err());
}

#[test]
fn error_codes_map_to_their_exit_codes() {
    // architecture §6.2: (code, category, exit code)
    let table: &[(&str, &str, u8)] = &[
        ("USAGE", "usage", 2),
        ("CONTRACT_UNSUPPORTED", "usage", 2),
        ("CONFIG_MISSING", "config", 4),
        ("CONFIG_INVALID", "config", 10),
        ("CONFIG_SCOPE", "config", 10),
        ("CONFIG_SCHEMA_NEWER", "config", 5),
        ("POLICY_DENIED", "policy", 3),
        ("CAPABILITY_DENIED", "policy", 3),
        ("SECRET_DETECTED", "policy", 3),
        ("OWNER_ONLY", "owner", 6),
        ("OWNER_ANSWER_REQUIRED", "owner", 6),
        ("PROTECTED_PATH_TOUCHED", "owner", 6),
        ("CHARTER_SCOPE", "owner", 6),
        ("FOREIGN_HANDOFF", "owner", 6),
        ("EXAM_INVALID", "owner", 6),
        ("RATCHET", "owner", 6),
        ("REBASELINE_PENDING", "owner", 6),
        ("GIT_FAILED", "git", 1),
        ("DIRTY_TREE", "git", 5),
        ("MERGE_CONFLICT", "git", 5),
        ("NOT_FAST_FORWARD", "git", 5),
        ("PUSH_REMOTE", "git", 3),
        ("NOT_PRIVATE", "git", 3),
        ("GATE_FAILED", "gate", 5),
        ("GATE_MISSING", "gate", 5),
        ("GATE_RUNNING", "gate", 5),
        ("REGEN_DIRTY", "gate", 5),
        ("PROOF_MISSING", "gate", 5),
        ("PROOF_STALE", "gate", 5),
        ("REVIEW_MISSING", "review", 5),
        ("REVIEW_UNDECIDED", "review", 5),
        ("REVIEW_INVALID", "review", 10),
        ("REVIEW_STALE", "review", 5),
        ("NOT_FOUND", "flow", 4),
        ("BRIEF_LINT", "flow", 10),
        ("BRIEF_UNCOMMITTED", "flow", 5),
        ("ACCEPTANCE_FAILED", "flow", 5),
        ("HOLD_ACTIVE", "flow", 5),
        ("BUDGET_HOLD", "flow", 5),
        ("RUN_ACTIVE", "flow", 5),
        ("REPORT_INVALID", "flow", 10),
        ("EVIDENCE_TOO_LARGE", "flow", 5),
        ("PROVIDER_UNAVAILABLE", "provider", 7),
        ("PROVIDER_AUTH", "provider", 7),
        ("EXECUTOR_FAILED", "provider", 7),
        ("IO", "io", 1),
        ("TXN_FAILED", "io", 1),
        ("TXN_CONFLICT", "io", 5),
        ("LOCK_TIMEOUT", "io", 5),
        ("INTERNAL", "internal", 1),
        ("VERSION_SKEW", "internal", 5),
    ];
    assert_eq!(ErrorCode::ALL.len(), table.len(), "every code is in the table");
    for (name, category, exit) in table {
        let code = ErrorCode::from_name(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
        assert_eq!(
            serde_json::to_value(code.category()).unwrap(),
            json!(category),
            "{name}"
        );
        assert_eq!(code.exit_code(), *exit, "{name}");
        assert_eq!(format!("{code:?}"), *name);
        assert_eq!(
            code.retryable(),
            matches!(*name, "PROVIDER_UNAVAILABLE" | "LOCK_TIMEOUT" | "GATE_RUNNING")
        );
    }
    let e = CasterError::new(ErrorCode::GateFailed, "verify failed").with_run("caster gate run --explain");
    assert_eq!(e.to_string(), "GATE_FAILED: verify failed");
    assert_eq!(e.category, Category::Gate);
    assert_eq!(e.exit_code(), 5);
    assert_eq!(
        e.remediation.unwrap().command.as_deref(),
        Some("caster gate run --explain")
    );
    let r = CasterError::new(ErrorCode::ProviderUnavailable, "request failed: timeout")
        .with_recovery(Recovery::RetryAfter { seconds: 30 });
    assert!(r.retryable);
    assert_eq!(
        serde_json::to_value(&r.recovery).unwrap(),
        json!({"kind":"retry_after","seconds":30})
    );
}

#[test]
fn roles_round_trip() {
    for r in ledger::Role::ALL {
        assert_eq!(serde_json::to_value(r).unwrap(), json!(r.as_str()));
        assert_eq!(ledger::Role::from_name(r.as_str()), Some(*r));
    }
    assert_eq!(ledger::Role::BriefWriter.agent_name(), Some("brief-writer"));
}

#[test]
fn secrets_expose_only_on_request() {
    let s = secret::Secret::new("value");
    assert_eq!(s.expose(), "value");
    assert!(!s.is_empty());
    assert!(secret::Secret::default().is_empty());
}

#[test]
fn flag_and_decision_values_accept_both_spellings_in_both_adapters() {
    use caster_contracts::review::DecisionValue;
    use caster_contracts::state::Flag;
    use clap::ValueEnum;
    for (text, want) in [
        ("stale_review", Flag::StaleReview),
        ("stale-review", Flag::StaleReview),
        ("gate-missing", Flag::GateMissing),
    ] {
        assert_eq!(
            serde_json::from_value::<Flag>(json!(text)).unwrap(),
            want,
            "{text} in JSON"
        );
        assert_eq!(Flag::from_str(text, false).unwrap(), want, "{text} on the command line");
    }
    for text in ["no-change", "no_change"] {
        assert_eq!(
            serde_json::from_value::<DecisionValue>(json!(text)).unwrap(),
            DecisionValue::NoChange
        );
        assert_eq!(DecisionValue::from_str(text, false).unwrap(), DecisionValue::NoChange);
    }
    // The canonical forms are unchanged: snake_case in JSON.
    assert_eq!(serde_json::to_value(Flag::StaleReview).unwrap(), json!("stale_review"));
}

#[test]
fn error_code_table_lists_charter_scope() {
    let code = ErrorCode::CharterScope;
    assert_eq!(code.as_str(), "CHARTER_SCOPE");
    assert_eq!(code.exit_code(), 6);
    assert!(ErrorCode::ALL.contains(&code));
}

/// `charter.opened` and the `charter` act (specialists §9.3): the goal rides in `reason`, the specialist on the
/// act and on the event, the opened slice and the act's `ts` on the event.
#[test]
fn charter_opened_event_round_trips() {
    let line = json!({"v":1,"ts":"2026-11-15T10:00:00Z","src":{"cli":"engine"},
        "kind":"charter.opened","id":"DOC0-S1","specialist":"alpha","act":"2026-11-15T09:59:00Z"});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "charter.opened");
    match &parsed.event {
        ledger::Event::CharterOpened(c) => {
            assert_eq!((c.id.as_str(), c.specialist.as_str()), ("DOC0-S1", "alpha"));
            assert_eq!(c.act, "2026-11-15T09:59:00Z");
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert_eq!(serde_json::to_value(&parsed).unwrap()["kind"], "charter.opened");

    let act = json!({"v":1,"ts":"2026-11-15T09:59:00Z","src":{"cli":"charter.open"},"kind":"owner.act",
        "act":"charter","reason":"tighten the canon","specialist":"alpha","provenance":{"tty":{"user":"owner"}}});
    let parsed: ledger::LedgerLine = serde_json::from_value(act).unwrap();
    match &parsed.event {
        ledger::Event::OwnerAct(a) => {
            assert_eq!(a.act, ledger::ActKind::Charter);
            assert_eq!(a.specialist.as_deref(), Some("alpha"));
        }
        other => panic!("unexpected event {other:?}"),
    }
}

/// `engine.committed` (specialists §3.4, §7.6): a commit the engine made from an owner act names its full SHA, what it
/// commits (`commit_kind`, since `kind` is the line's tag) and the act's `ts`, and validates against the ledger's
/// schema. Golden provenance reads it: an integration commit no `merged` and no `engine.committed` line names is the
/// owner's own.
#[test]
fn engine_committed_line_round_trips() {
    let sha = "e".repeat(40);
    let line = json!({"v":1,"ts":"2026-12-05T10:00:00Z","src":{"engine":true},"kind":"engine.committed",
        "sha":sha,"commit_kind":"known_bad","act":"2026-12-05T09:59:00Z"});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "engine.committed");
    let ledger::Event::EngineCommitted(c) = &parsed.event else {
        panic!("unexpected event {:?}", parsed.event)
    };
    assert_eq!(
        (c.sha.as_str(), c.commit_kind, c.act.as_str()),
        (sha.as_str(), ledger::EngineCommitKind::KnownBad, "2026-12-05T09:59:00Z")
    );
    assert_eq!(serde_json::to_value(&parsed).unwrap(), line, "written back as read");
    let ledger_schema = jsonschema::validator_for(schema::schema("caster.ledger/1").unwrap().as_value()).unwrap();
    assert!(ledger_schema.is_valid(&line));
    for (k, word) in [
        (ledger::EngineCommitKind::Notes, "notes"),
        (ledger::EngineCommitKind::KnownBad, "known_bad"),
        (ledger::EngineCommitKind::Golden, "golden"),
        (ledger::EngineCommitKind::Debt, "debt"),
        (ledger::EngineCommitKind::Remeasure, "remeasure"),
    ] {
        assert_eq!(serde_json::to_value(k).unwrap(), word);
    }
    // A kind this version does not know still reads, as `other`, so the line keeps naming its commit: a newer
    // caster's engine commit never passes for the owner's own.
    let newer: ledger::LedgerLine =
        serde_json::from_value(json!({"kind":"engine.committed","sha":sha,"commit_kind":"accepted_baseline"})).unwrap();
    let ledger::Event::EngineCommitted(c) = &newer.event else {
        panic!("unexpected event {:?}", newer.event)
    };
    assert_eq!(
        (c.sha.as_str(), c.commit_kind),
        (sha.as_str(), ledger::EngineCommitKind::Other)
    );
}

/// `ratchet.ran` (specialists §7.6): a proof step's kill table names the slice, the step, the pair, the subject, the
/// candidate exams, each row (`expect` `pass` or `fail`, the value when one was read) and each mutant's drawn
/// parameters, and validates against the ledger's schema; it passes only when every row holds.
#[test]
fn ratchet_ran_line_round_trips() {
    let (lane, base, subject) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let line = json!({"v":1,"ts":"2026-12-05T10:00:00Z","src":{"engine":true},"kind":"ratchet.ran",
        "id":"DOC1-S1","step":"20261205-0001-proof-DOC1-S1","lane_head":lane,"integration":base,"subject":subject,
        "exam":["specialists/alpha/proof/exam.toml"],
        "rows":[{"item":"alpha.edge","against":"golden/alpha.shot","expect":"pass","value":0.5,"ok":true},
                {"item":"alpha.edge","against":"mutants.toml#1","expect":"fail","value":0.5,"ok":false,
                 "note":"not killed: it passes"}],
        "params":[{"against":"mutants.toml#1","item":"alpha.edge","op":"smudge",
                   "golden":"golden/alpha.shot/shot.txt","values":{"level":"7"}}]});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "ratchet.ran");
    let ledger::Event::RatchetRan(t) = &parsed.event else {
        panic!("unexpected event {:?}", parsed.event)
    };
    assert_eq!(
        (t.rows[0].expect, t.rows[1].expect, t.params[0].values["level"].as_str()),
        (proof::KillExpect::Pass, proof::KillExpect::Fail, "7")
    );
    assert!(!t.passed(), "a row that does not hold fails the table");
    assert!(
        proof::KillTable::default().passed(),
        "a table with no row has nothing to kill"
    );
    assert_eq!(serde_json::to_value(&parsed).unwrap(), line, "written back as read");
    let ledger_schema = jsonschema::validator_for(schema::schema("caster.ledger/1").unwrap().as_value()).unwrap();
    assert!(ledger_schema.is_valid(&line));
}

/// `request.planned` and `request.answered` (specialists §5.1, §9.1): an intake outcome names its request and the
/// plan step that took it in, with the slices planned or the answer's lines, and a one-line summary.
#[test]
fn request_outcome_events_round_trip() {
    let planned = json!({"v":1,"ts":"2026-11-15T10:00:00Z","src":{"engine":true},"kind":"request.planned",
        "request":"R3","step":"20261115-0004-plan","slices":["DOC1-S1","DOC1-S2"],"summary":"two slices"});
    let parsed: ledger::LedgerLine = serde_json::from_value(planned.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "request.planned");
    match &parsed.event {
        ledger::Event::RequestPlanned(p) => {
            assert_eq!((p.request.as_str(), p.step.as_str()), ("R3", "20261115-0004-plan"));
            assert_eq!(p.slices, ["DOC1-S1", "DOC1-S2"]);
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert_eq!(serde_json::to_value(&parsed).unwrap(), planned);

    let answered = json!({"v":1,"ts":"2026-11-15T10:00:00Z","src":{"engine":true},"kind":"request.answered",
        "request":"R4","step":"20261115-0005-plan","summary":"answered","answer":["It is in docs/guide.md."]});
    let parsed: ledger::LedgerLine = serde_json::from_value(answered.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "request.answered");
    match &parsed.event {
        ledger::Event::RequestAnswered(a) => {
            assert_eq!((a.request.as_str(), a.answer.len()), ("R4", 1));
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert_eq!(serde_json::to_value(&parsed).unwrap(), answered);
}

/// `StepRecord.request` (specialists §5.1): an intake plan step names the request it takes in; any other step, and
/// a record written before the field, reads as none and writes no key.
/// `owner state`'s requests (specialists §5.1): omitted when none; an open one carries no quote, a held one its
/// tasks, threshold, estimate and whether a go lets it on; both validate against the schema.
#[test]
fn owner_state_requests_round_trip_and_omit_empty_quote() {
    let empty = serde_json::to_value(state::OwnerState::default()).unwrap();
    assert!(empty.get("requests").is_none(), "{empty}");
    let mut open = state::OwnerRequest::default();
    open.id = "R2".into();
    open.to = vec!["head".into()];
    open.text = "add a retry test".into();
    open.at = "2026-11-15T10:00:00Z".parse().unwrap();
    let mut held = open.clone();
    held.id = "R1".into();
    let mut q = state::RequestQuote::default();
    q.tasks = 22;
    q.hold_over = 15;
    q.eta_min = Some(540);
    q.eta_sample = 20;
    q.go = true;
    held.quote = Some(q);
    let mut owner = state::OwnerState::default();
    owner.requests = vec![held, open];
    let v = serde_json::to_value(&owner).unwrap();
    assert_eq!(
        v["requests"],
        json!([
            {"id":"R1","to":["head"],"text":"add a retry test","at":"2026-11-15T10:00:00Z",
             "quote":{"tasks":22,"hold_over":15,"eta_min":540,"eta_sample":20,"go":true}},
            {"id":"R2","to":["head"],"text":"add a retry test","at":"2026-11-15T10:00:00Z"}
        ])
    );
    assert_eq!(round_trip(&owner), owner);
    let ov = jsonschema::validator_for(schema::schema("caster.owner.state/1").unwrap().as_value()).unwrap();
    assert!(ov.is_valid(&v));
}

/// `proof.ran` (`caster.receipt/1`, specialists §7.3 step 9): a receipt names its slice, its step, the lane head, the
/// integration head and the subject, each run with its arguments, value, result and evidence, the variation, the
/// fingerprint and the label, and validates against its own schema and the ledger's. A line missing a field never
/// reads as passing: a run without a result is `missing`, a receipt without a label `failed`. `proof` is a step kind
/// with no role, run as a job, and a `next` action.
#[test]
fn receipt_round_trips_with_defaults() {
    let (lane, integration, subject) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let line = json!({"v":1,"ts":"2026-12-04T10:00:00Z","src":{"engine":true},"kind":"proof.ran",
        "id":"ALP1-S2","step":"20261204-0007-proof","lane_head":lane,"integration":integration,"subject":subject,
        "items":[
            {"item":"alpha.capture","args":{"scene":"one"},"value":0.04,"result":"pass",
             "evidence":"evidence/ALP1-S2/aaaaaaaa/alpha.capture"},
            {"item":"alpha.measure","args":{},"result":"not_armed"}],
        "variation":{"seed":7},
        "fingerprint":{"os":"Linux 6.1 x86_64","commands":[{"command":"git --version","output":"git version 2.47.0"}]},
        "label":"failed"});
    let parsed: ledger::LedgerLine = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(parsed.event.kind(), "proof.ran");
    let ledger::Event::ProofRan(r) = &parsed.event else {
        panic!("unexpected event {:?}", parsed.event)
    };
    assert_eq!((r.id.as_str(), r.step.as_str()), ("ALP1-S2", "20261204-0007-proof"));
    assert_eq!(
        (&r.lane_head, &r.integration, &r.subject),
        (&lane, &integration, &subject)
    );
    assert_eq!(r.items.len(), 2);
    assert_eq!(r.items[0].args.get("scene").map(String::as_str), Some("one"));
    assert_eq!(
        (r.items[0].value, r.items[0].result),
        (Some(0.04), proof::ItemResult::Pass)
    );
    assert_eq!(
        (r.items[1].value, r.items[1].result),
        (None, proof::ItemResult::NotArmed)
    );
    assert!(r.items[1].evidence.is_empty());
    assert_eq!(r.variation.seed, Some(7));
    assert_eq!(r.fingerprint.commands[0].output, "git version 2.47.0");
    assert_eq!(r.label, proof::ReceiptLabel::Failed);
    assert_eq!(serde_json::to_value(&parsed).unwrap(), line, "written back as read");
    let receipt = jsonschema::validator_for(schema::schema(proof::RECEIPT_CONTRACT).unwrap().as_value()).unwrap();
    assert!(receipt.is_valid(&serde_json::to_value(r).unwrap()));
    let ledger_schema = jsonschema::validator_for(schema::schema("caster.ledger/1").unwrap().as_value()).unwrap();
    assert!(ledger_schema.is_valid(&line));

    // Defaults never pass.
    let bare: ledger::LedgerLine =
        serde_json::from_value(json!({"kind":"proof.ran","items":[{"item":"alpha.capture"}]})).unwrap();
    let ledger::Event::ProofRan(r) = &bare.event else {
        panic!("unexpected event {:?}", bare.event)
    };
    assert_eq!(r.label, proof::ReceiptLabel::Failed);
    assert_eq!(
        (r.items[0].value, r.items[0].result),
        (None, proof::ItemResult::Missing)
    );
    assert_eq!(r.variation.seed, None);
    // A word this version does not know fails the line, which the ledger reader then skips: no receipt, never a pass.
    for bad in [
        json!({"kind":"proof.ran","label":"bogus"}),
        json!({"kind":"proof.ran","items":[{"result":"ok"}]}),
    ] {
        assert!(serde_json::from_value::<ledger::LedgerLine>(bad).is_err());
    }
    let empty = serde_json::to_value(proof::Receipt::default()).unwrap();
    assert!(receipt.is_valid(&empty), "{empty}");
    assert!(
        empty["variation"].as_object().is_some_and(|v| v.is_empty()),
        "no seed drawn, none written"
    );

    // Each word as serde writes it.
    for r in [
        proof::ItemResult::Pass,
        proof::ItemResult::Fail,
        proof::ItemResult::Timeout,
        proof::ItemResult::Crash,
        proof::ItemResult::Missing,
        proof::ItemResult::NotArmed,
    ] {
        assert_eq!(serde_json::to_value(r).unwrap(), r.as_str());
    }
    for l in [
        proof::ReceiptLabel::Passed,
        proof::ReceiptLabel::Failed,
        proof::ReceiptLabel::Claimed,
    ] {
        assert_eq!(serde_json::to_value(l).unwrap(), l.as_str());
    }

    // The step kind and the action.
    let kind = engine::StepKind::Proof;
    assert_eq!(
        (kind.as_str(), kind.role(), kind.is_agent(), kind.in_main_checkout()),
        ("proof", None, false, false)
    );
    assert_eq!(serde_json::to_value(kind).unwrap(), "proof");
    let rec: engine::StepRecord = serde_json::from_value(json!({"v":1,"step":"s","kind":"proof"})).unwrap();
    assert_eq!(rec.kind, kind);
    assert_eq!(serde_json::to_value(state::ActionKind::Proof).unwrap(), "proof");
}

#[test]
fn step_record_request_roundtrips_and_defaults_none() {
    let rec: engine::StepRecord = serde_json::from_value(json!({"v":1,"step":"s","kind":"plan"})).unwrap();
    assert_eq!(rec.request, None);
    assert!(serde_json::to_value(&rec).unwrap().get("request").is_none());
    let mut rec = engine::StepRecord::default();
    rec.kind = engine::StepKind::Plan;
    rec.request = Some("R7".into());
    assert_eq!(round_trip(&rec).request.as_deref(), Some("R7"));
}

/// `StepAgent.specialist` (specialists §9.1): a step of a specialist carries its ID; a record written before the
/// field, or for a step of no specialist, reads as none and writes no key.
#[test]
fn step_agent_specialist_roundtrips_and_defaults_none() {
    let old = json!({"role":"lane","model":"opus","session_id":"s","pid":null,"pid_started":null,"cwd":"/w"});
    let agent: engine::StepAgent = serde_json::from_value(old).unwrap();
    assert_eq!(agent.specialist, None);
    let text = serde_json::to_value(&agent).unwrap();
    assert!(text.get("specialist").is_none(), "{text}");

    let mut agent = engine::StepAgent::default();
    agent.role = ledger::Role::Lane;
    agent.specialist = Some("alpha".into());
    let back = round_trip(&agent);
    assert_eq!(back.specialist.as_deref(), Some("alpha"));
    assert_eq!(serde_json::to_value(&agent).unwrap()["specialist"], "alpha");
}

#[test]
fn step_agent_contract_rev_roundtrips_and_defaults_none() {
    let old = json!({"role":"lane","model":"opus","session_id":"s","pid":null,"pid_started":null,"cwd":"/w",
                     "specialist":"alpha"});
    let agent: engine::StepAgent = serde_json::from_value(old).unwrap();
    assert_eq!(agent.contract_rev, None);
    assert!(serde_json::to_value(&agent).unwrap().get("contract_rev").is_none());

    let mut agent = engine::StepAgent::default();
    agent.specialist = Some("alpha".into());
    agent.contract_rev = Some("0123abcd".into());
    assert_eq!(round_trip(&agent).contract_rev.as_deref(), Some("0123abcd"));
    assert_eq!(serde_json::to_value(&agent).unwrap()["contract_rev"], "0123abcd");
}

/// Specialists §9.2 (SP2.c): a step's echo check and Claude Code version, and the engine's paused specialists and
/// confirmed contracts, read back; records and states written before them read with none.
#[test]
fn step_agent_echo_and_engine_pauses_roundtrip_and_default_none() {
    let old = json!({"role":"lane","model":"opus","session_id":"s","cwd":"/w","specialist":"alpha",
                     "contract_rev":"0123abcd"});
    let agent: engine::StepAgent = serde_json::from_value(old).unwrap();
    assert_eq!((agent.claude_version.as_deref(), agent.echo), (None, None));
    let v = serde_json::to_value(&agent).unwrap();
    assert!(v.get("claude_version").is_none() && v.get("echo").is_none(), "{v}");

    let mut agent = engine::StepAgent::default();
    agent.claude_version = Some("2.1.0".into());
    agent.echo = Some(engine::EchoCheck::Missing);
    assert_eq!(round_trip(&agent), agent);
    assert_eq!(serde_json::to_value(&agent).unwrap()["echo"], "missing");

    let state: engine::EngineState = serde_json::from_value(json!({"v":1,"state":"running"})).unwrap();
    assert!(state.paused_specialists.is_empty() && state.confirmed_contracts.is_empty());
    let v = serde_json::to_value(&state).unwrap();
    assert!(
        v.get("paused_specialists").is_none() && v.get("confirmed_contracts").is_none(),
        "{v}"
    );
    let mut state = engine::EngineState::default();
    let mut paused = engine::PausedSpecialist::default();
    paused.specialist = "alpha".into();
    paused.step = "20260101-0001-build-DOC1-S1".into();
    paused.question = Some(3);
    state.paused_specialists.push(paused);
    let mut confirmed = engine::ConfirmedContract::default();
    confirmed.specialist = "head".into();
    confirmed.claude_version = "2.1.0".into();
    confirmed.contract_rev = "0123abcd".into();
    state.confirmed_contracts.push(confirmed);
    assert_eq!(round_trip(&state), state);
}

/// `StepRecord.job` (specialists §7.3, SP11.a): a job step names its worker, directory, `job.json` digest and item
/// counts; a record written before the field, and every step that runs no job, reads as none and writes no key.
#[test]
fn job_record_round_trips_with_defaults() {
    let old = json!({"v":1,"step":"20260101-0001-worktree-G1-S1","kind":"worktree","state":"running"});
    let rec: engine::StepRecord = serde_json::from_value(old).unwrap();
    assert_eq!(rec.job, None);
    assert!(serde_json::to_value(&rec).unwrap().get("job").is_none());

    let job: engine::StepJob = serde_json::from_value(json!({"dir": "/ops/engine/jobs/s"})).unwrap();
    assert_eq!((job.pid, job.pid_started, job.items, job.done), (None, None, 0, 0));
    assert!(job.digest.is_empty());

    let mut job = engine::StepJob::default();
    job.pid = Some(4321);
    job.pid_started = Some(1_700_000_000);
    job.dir = "/ops/engine/jobs/20260101-0001-worktree-G1-S1".into();
    job.digest = "ab".repeat(32);
    job.items = 3;
    job.done = 1;
    let mut rec = engine::StepRecord::default();
    rec.step = "20260101-0001-worktree-G1-S1".into();
    rec.kind = engine::StepKind::Worktree;
    rec.job = Some(job.clone());
    let back = round_trip(&rec);
    assert_eq!(back.job.as_ref(), Some(&job));
    let v = serde_json::to_value(&rec).unwrap();
    assert_eq!(v["job"]["items"], 3);
    assert_eq!(v["job"]["done"], 1);
    assert!(v.get("agent").is_none(), "a job step has no agent: {v}");
}
