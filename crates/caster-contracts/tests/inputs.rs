//! Every op input builds a valid clap command next to the global flags of architecture §8.1, and parses the
//! command lines of §8.2.

use caster_contracts::input::*;
use clap::{Arg, ArgAction, Args, Command, FromArgMatches};

/// The global flags the CLI adapter adds (architecture §8.1).
fn root() -> Command {
    let flag = |id: &'static str| Arg::new(id).long(id).global(true).action(ArgAction::SetTrue);
    Command::new("caster")
        .arg(flag("json"))
        .arg(Arg::new("format").long("format").global(true))
        .arg(Arg::new("project").short('C').long("project").global(true))
        .arg(Arg::new("config").long("config").global(true))
        .arg(flag("plan").visible_alias("dry-run"))
        .arg(flag("yes"))
        .arg(flag("quiet"))
        .arg(flag("no-color"))
        .arg(flag("timings"))
        .arg(Arg::new("contract").long("contract").global(true))
}

fn command<T: Args>() -> Command {
    root().subcommand(T::augment_args(Command::new("op")))
}

fn parse<T: Args + FromArgMatches>(argv: &[&str]) -> Result<T, clap::Error> {
    let mut full = vec!["caster", "op"];
    full.extend_from_slice(argv);
    let m = command::<T>().try_get_matches_from(full)?;
    T::from_arg_matches(m.subcommand_matches("op").unwrap())
}

macro_rules! check_all {
    ($($t:ty),* $(,)?) => {{ $( command::<$t>().debug_assert(); )* [$(stringify!($t)),*].len() }};
}

#[test]
fn every_input_builds_a_clap_command_next_to_the_global_flags() {
    let n = check_all!(
        InitInput,
        SetupInput,
        UninstallInput,
        RollbackInput,
        AdoptCommitInput,
        DoctorInput,
        ConfigShowInput,
        ConfigGetInput,
        ConfigValidateInput,
        ConfigPathsInput,
        ConfigExplainInput,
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
        SpecialistHireInput,
        QueueNoteInput,
        QueueShowInput,
        MeasureCostInput,
        MeasureTimelineInput,
        MeasureContextInput,
        MeasureForksInput,
        WorkflowRenderInput,
    );
    // One input per op of the command tree (architecture §8.2).
    assert_eq!(n, 79);
}

#[test]
fn inputs_parse_the_documented_command_lines() {
    let init: InitInput = parse(&["--preset", "rust"]).unwrap();
    assert_eq!(init.preset, PresetArg::Rust);
    assert_eq!(init.hooks, HooksMode::Chain);
    assert_eq!(init.verify, None);
    let init: InitInput = parse(&["--yes", "--verify=cargo test --workspace"]).unwrap();
    assert_eq!(init.verify.as_deref(), Some("cargo test --workspace"));
    let _: AdoptCommitInput = parse(&["--plan"]).unwrap();

    let s: SliceNewInput = parse(&["G1-S2", "--title", "Parse", "--depends", "G1-S1", "G0-S9"]).unwrap();
    assert_eq!((s.id.as_str(), s.depends.len()), ("G1-S2", 2));

    let d: ReviewDecideInput = parse(&["G1-S2", "3", "no-change", "--reason", "covered"]).unwrap();
    assert_eq!(d.decision, caster_contracts::review::DecisionValue::NoChange);
    assert_eq!(serde_json::to_value(d.decision).unwrap(), "no_change");

    let c: BriefCommitInput = parse(&["G1-S1", "G1-S2", "-m", "two briefs"]).unwrap();
    assert_eq!((c.ids.len(), c.summary.as_str()), (2, "two briefs"));

    let w: GateWaitInput = parse(&[]).unwrap();
    assert_eq!(w.timeout, 540);
    assert!(
        parse::<GateWaitInput>(&["--timeout", "541"]).is_err(),
        "gate wait stays under the Bash cap"
    );
    assert_eq!(serde_json::from_str::<GateWaitInput>("{}").unwrap().timeout, 540);

    let show: SliceShowInput = parse(&["G1-S2", "--include", "evidence,review"]).unwrap();
    assert_eq!(show.include, [IncludePart::Evidence, IncludePart::Review]);

    assert!(parse::<BriefLintInput>(&[]).is_err(), "an ID or --all");
    assert!(parse::<BriefLintInput>(&["--all"]).unwrap().all);
    assert!(parse::<RollbackInput>(&["--list"]).unwrap().list);
    assert!(parse::<StatusInput>(&["--card", "--full"]).is_err());
    assert!(parse::<DecisionAddInput>(&["--from-question", "3"]).is_ok());
    assert!(parse::<DecisionAddInput>(&[]).is_err());

    let ap: AllowProtectedInput = parse(&["G1-S2", "--path", "caster.toml", "--path", ".github/**"]).unwrap();
    assert_eq!(ap.paths, ["caster.toml", ".github/**"]);
    assert_eq!((ap.sha, ap.loosen.len()), (None, 0));
    // Specialists §9.3, §6.5: the refused commit and repeatable loosenings.
    let ap: AllowProtectedInput = parse(&[
        "DOC0-S1",
        "--sha",
        "0a1b2c3d",
        "--loosen",
        "exam.capture.threshold=0.08",
        "--loosen",
        "exam.capture.tier=metric",
        "--path",
        "specialists/alpha/proof/**",
    ])
    .unwrap();
    assert_eq!(ap.sha.as_deref(), Some("0a1b2c3d"));
    assert_eq!(ap.loosen, ["exam.capture.threshold=0.08", "exam.capture.tier=metric"]);
    assert_eq!(ap.paths, ["specialists/alpha/proof/**"]);

    // Specialists §6.5: the slice and the refused commit, both required; or the re-measure's head alone.
    let ba: BaselineAcceptInput = parse(&["G1-S2", "0a1b2c3d"]).unwrap();
    assert_eq!(
        (ba.id.as_deref(), ba.sha.as_deref(), ba.env.as_deref()),
        (Some("G1-S2"), Some("0a1b2c3d"), None)
    );
    assert!(parse::<BaselineAcceptInput>(&["G1-S2"]).is_err());
    let env: BaselineAcceptInput = parse(&["--env", "0a1b2c3d"]).unwrap();
    assert_eq!((env.id, env.sha, env.env.as_deref()), (None, None, Some("0a1b2c3d")));
    assert!(parse::<BaselineAcceptInput>(&["G1-S2", "0a1b2c3d", "--env", "0a1b2c3d"]).is_err());
    assert!(parse::<BaselineAcceptInput>(&[]).is_err());

    // Specialists §5.1: one or more names, then the text; the text is the last argument.
    let rq: RequestInput = parse(&["head", "plan the next milestone"]).unwrap();
    assert_eq!(
        (rq.to.as_slice(), rq.text.as_str()),
        (&["head".to_string()][..], "plan the next milestone")
    );
    let rq: RequestInput = parse(&["alpha", "Lead", "split the parser", "--plan"]).unwrap();
    assert_eq!((rq.to.len(), rq.text.as_str()), (2, "split the parser"));
    assert!(parse::<RequestInput>(&["head"]).is_err(), "a name without a text");
    let c: CancelInput = parse(&["R12"]).unwrap();
    assert_eq!(c.request, "R12");

    // Specialists §9.3: the specialist, then the goal as one argument; the plan commit is asked for.
    let co: CharterOpenInput = parse(&["alpha", "tighten the canon", "--commit"]).unwrap();
    assert_eq!(
        (co.specialist.as_str(), co.goal.as_str(), co.commit),
        ("alpha", "tighten the canon", true)
    );
    assert!(
        parse::<CharterOpenInput>(&["alpha"]).is_err(),
        "a specialist without a goal"
    );
    assert!(
        parse::<CharterOpenInput>(&["alpha", "tighten", "the canon"]).is_err(),
        "an unquoted goal"
    );

    // Specialists §6.1: the ID, and the draft directory optionally.
    let h: SpecialistHireInput = parse(&["alpha", "--from", "build/hire/alpha"]).unwrap();
    assert_eq!((h.id.as_str(), h.from.as_deref()), ("alpha", Some("build/hire/alpha")));
    let h: SpecialistHireInput = parse(&["alpha"]).unwrap();
    assert_eq!(h.from, None);
    assert!(parse::<SpecialistHireInput>(&[]).is_err(), "no ID");

    let wf: WorkflowRenderInput = parse(&["review-fix", "--ids", "G1-S1", "G1-S2"]).unwrap();
    assert_eq!(wf.kind, caster_contracts::flow::WorkflowKind::ReviewFix);

    // The global flags stay global: `--plan` and `--json` after an op's own arguments are not its arguments.
    let m = command::<LaneCleanInput>()
        .try_get_matches_from(["caster", "op", "--merged", "--plan", "--json"])
        .unwrap();
    assert!(m.get_flag("plan") && m.get_flag("json"));
}

#[test]
fn inputs_read_mcp_arguments() {
    let v = serde_json::json!({"stage": "signed_off", "flag": "stale_review", "limit": 20});
    let s: SliceListInput = serde_json::from_value(v).unwrap();
    assert_eq!(s.stage, Some(caster_contracts::state::Stage::SignedOff));
    assert_eq!(s.flag, Some(caster_contracts::state::Flag::StaleReview));
    let schema = schemars::schema_for!(SliceListInput);
    assert!(schema.as_value()["properties"]["limit"].is_object());
    assert!(
        schema.as_value().get("required").is_none(),
        "every MCP argument is optional"
    );
}
