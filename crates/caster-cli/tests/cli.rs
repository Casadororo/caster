//! The CLI adapter over a fake registry (architecture §6.1 to §6.3, §8.1): the generated tree and its help, the
//! envelope on every path with the exit code of each error class, the output formats, `--plan`, `--timings`,
//! `--contract`, completions, and parity with the JSON path the MCP server runs.

use caster_cli::{COMPLETIONS_CONTRACT, HELP_CONTRACT, VERSION, command, completions, envelope, run_with};
use caster_contracts::config::ProjectConfig;
use caster_contracts::input::{
    BriefLintInput, GateRunInput, HoldInput, MeasureCostInput, PushInput, QueueNoteInput, QuotaInput, SliceListInput,
    SliceShowInput, StatusInput,
};
use caster_contracts::{CasterError, Envelope, ErrorCode, Meta, Recovery, Warning};
use caster_op::{
    ConfigSource, Ctx, Effect, Family, Format, GlobalOpts, McpFamily, McpMeta, Op, ProjectHandle, Registry, RenderOpts,
    RenderText, Rendered, fakes,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

caster_op::declare_output!(Out);

macro_rules! output {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, Default, PartialEq, Serialize, caster_op::schemars::JsonSchema)]
        #[schemars(crate = "caster_op::schemars")]
        struct $name { $($field: $ty),* }
    };
}

output!(Card { project: String, card: bool, warnings: Vec<String> });
output!(Row {
    id: String,
    stage: String
});
output!(Rows { rows: Vec<Row>, next_cursor: Option<String> });
output!(Lint { ok: bool, findings: Vec<String> });
output!(Note {
    line: String,
    planned: bool
});

impl RenderText for Out<Card> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if opts.quiet {
            out.push_str(&self.project);
            return;
        }
        out.push_str(&format!("project {}\n", self.project));
        for w in &self.warnings {
            out.push_str(&format!("warning: {w}\n"));
        }
    }
}

impl RenderText for Out<Rows> {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        if opts.format == Format::Md {
            out.push_str("| ID | Stage |\n|---|---|\n");
            for r in &self.rows {
                out.push_str(&format!("| {} | {} |\n", r.id, r.stage));
            }
            return;
        }
        for r in &self.rows {
            out.push_str(&format!("{} {}\n", r.id, r.stage));
        }
    }
}

impl RenderText for Out<Row> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        out.push_str(&format!("{} {}\n", self.id, self.stage));
    }
}

impl RenderText for Out<Lint> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        for f in &self.findings {
            out.push_str(&format!("{f}\n"));
        }
    }
}

impl RenderText for Out<Note> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let verb = if self.planned { "would add" } else { "added" };
        out.push_str(&format!("{verb}: {}\n", self.line));
    }
}

macro_rules! op {
    ($ty:ident, $name:literal, [$($cli:literal),+], $effect:ident, $about:literal, $mcp:expr, $input:ty,
     $output:ty, |$ctx:ident, $inp:ident| $body:expr) => {
        struct $ty;
        impl Op for $ty {
            const NAME: &'static str = $name;
            const CLI: &'static [&'static str] = &[$($cli),+];
            const FAMILY: Family = Family::State;
            const EFFECT: Effect = Effect::$effect;
            const ABOUT: &'static str = $about;
            const DATA_CONTRACT: &'static str = concat!("caster.", $name, "/1");
            const MCP: Option<McpMeta> = $mcp;
            type Input = $input;
            type Output = Out<$output>;
            #[allow(unused_variables)]
            fn run($ctx: &Ctx, $inp: Self::Input) -> Result<Self::Output, CasterError> {
                $body.map(Out)
            }
        }
    };
}

op!(
    StatusOp,
    "status",
    ["status"],
    Read,
    "The project's state",
    None,
    StatusInput,
    Card,
    |ctx, input| {
        Ok::<_, CasterError>(Card {
            project: ctx.project()?.id.clone(),
            card: input.card,
            warnings: vec!["W_STALE_WORKTREE: 2 merged worktrees".into(), "3 slices ready".into()],
        })
    }
);

op!(
    SliceListOp,
    "slice.list",
    ["slice", "list"],
    Read,
    "List slices with their stage",
    None,
    SliceListInput,
    Rows,
    |ctx, input| {
        let all = [("G1-S1", "merged"), ("G1-S2", "built"), ("G2-S1", "planned")];
        let n = input.limit.map_or(all.len(), |l| l as usize).min(all.len());
        let rows = all[..n]
            .iter()
            .map(|(id, stage)| Row {
                id: (*id).into(),
                stage: (*stage).into(),
            })
            .collect();
        Ok::<_, CasterError>(Rows {
            rows,
            next_cursor: (n < all.len()).then(|| n.to_string()),
        })
    }
);

op!(
    SliceShowOp,
    "slice.show",
    ["slice", "show"],
    Read,
    "Show one slice",
    None,
    SliceShowInput,
    Row,
    |ctx, input| match input.id.as_str() {
        "G1-S1" => Ok(Row {
            id: input.id.clone(),
            stage: "merged".into()
        }),
        other => Err(CasterError::new(ErrorCode::NotFound, format!("no slice {other}")).with_run("caster slice list")),
    }
);

op!(
    BriefLintOp,
    "brief.lint",
    ["brief", "lint"],
    Read,
    "Lint briefs",
    None,
    BriefLintInput,
    Lint,
    |ctx, input| {
        Ok::<_, CasterError>(Lint {
            ok: false,
            findings: vec!["G1-S1 BR003 no acceptance block".into()],
        })
    }
);

op!(
    GateRunOp,
    "gate.run",
    ["gate", "run"],
    Ops,
    "Run the gate",
    None,
    GateRunInput,
    Note,
    |ctx, input| {
        Err::<Note, _>(
            CasterError::new(ErrorCode::GateFailed, "verify failed at step 2 (exit 101)")
                .with_run("caster gate run --explain"),
        )
    }
);

op!(
    PushOp,
    "push",
    ["push"],
    Remote,
    "Push the integration branch",
    None,
    PushInput,
    Note,
    |ctx, input| {
        Err::<Note, _>(CasterError::new(
            ErrorCode::PushRemote,
            "the remote URL does not match git.remote_url",
        ))
    }
);

op!(
    HoldOp,
    "hold",
    ["hold"],
    Owner,
    "Hold every launch",
    None,
    HoldInput,
    Note,
    |ctx, input| {
        Ok::<_, CasterError>(Note {
            line: "held".into(),
            planned: false,
        })
    }
);

op!(
    QuotaOp,
    "quota",
    ["quota"],
    Read,
    "Quota windows",
    None,
    QuotaInput,
    Note,
    |ctx, input| {
        Err::<Note, _>(
            CasterError::new(ErrorCode::ProviderUnavailable, "request failed: timeout")
                .with_recovery(Recovery::RetryAfter { seconds: 60 }),
        )
    }
);

op!(
    CostOp,
    "measure.cost",
    ["measure", "cost"],
    Read,
    "Token cost",
    None,
    MeasureCostInput,
    Note,
    |ctx, input| {
        if input.compare {
            panic!("the cost parser broke");
        }
        Err::<Note, _>(CasterError::new(
            ErrorCode::Usage,
            "measure cost: no transcript matches the targets",
        ))
    }
);

op!(
    QueueNoteOp,
    "queue.note",
    ["queue", "note"],
    Ops,
    "Add a note to today's queue",
    Some(McpMeta::new("queue_note", McpFamily::Core, McpMeta::SCRIBE_ROLES)),
    QueueNoteInput,
    Note,
    |ctx, input| Ok::<_, CasterError>(Note {
        line: input.text.clone(),
        planned: ctx.plan_only()
    })
);

fn registry() -> Registry {
    let mut r = Registry::new();
    r.add::<StatusOp>();
    r.add::<SliceListOp>();
    r.add::<SliceShowOp>();
    r.add::<BriefLintOp>();
    r.add::<GateRunOp>();
    r.add::<PushOp>();
    r.add::<HoldOp>();
    r.add::<QuotaOp>();
    r.add::<CostOp>();
    r.add::<QueueNoteOp>();
    r
}

fn project_ctx() -> Ctx {
    let mut ctx = fakes::ctx(Path::new("."));
    let mut config = ProjectConfig::default();
    config.project.id = "acme-api".into();
    ctx.project = Some(ProjectHandle::new(
        config,
        ConfigSource::MainRoot,
        PathBuf::from("/repo"),
        PathBuf::from("/repo"),
        PathBuf::from("/ops/acme-api"),
    ));
    ctx
}

#[derive(Debug)]
struct Run {
    code: u8,
    out: String,
    err: String,
}

impl Run {
    /// The one envelope on stdout.
    fn envelope(&self) -> Value {
        let lines: Vec<&str> = self.out.lines().collect();
        assert_eq!(lines.len(), 1, "exactly one envelope on stdout: {self:?}");
        let v: Value = serde_json::from_str(lines[0]).expect("the envelope is JSON");
        assert_matches_envelope_schema(&v);
        v
    }
}

fn run_with_ctx(args: &[&str], make_ctx: &dyn Fn(&GlobalOpts) -> Result<Ctx, CasterError>) -> Run {
    let argv: Vec<OsString> = std::iter::once("caster")
        .chain(args.iter().copied())
        .map(OsString::from)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_with(&registry(), argv, make_ctx, &mut out, &mut err);
    Run {
        code,
        out: String::from_utf8(out).expect("UTF-8 stdout"),
        err: String::from_utf8(err).expect("UTF-8 stderr"),
    }
}

fn run(args: &[&str]) -> Run {
    run_with_ctx(args, &|_| Ok(project_ctx()))
}

fn assert_matches_envelope_schema(v: &Value) {
    let schema = caster_op::schemars::schema_for!(Envelope).to_value();
    let validator = jsonschema::validator_for(&schema).expect("the envelope schema compiles");
    let errors: Vec<String> = validator.iter_errors(v).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{v}: {errors:?}");
    assert_eq!(v["contract"], "caster/1");
    assert_eq!(v["meta"]["version"], VERSION);
    let ok = v["ok"].as_bool().unwrap();
    assert_eq!(v.get("data").is_some(), ok, "data on success only: {v}");
    assert_eq!(v.get("error").is_some(), !ok, "error on failure only: {v}");
}

macro_rules! assert_envelope_snapshot {
    ($name:expr, $value:expr) => {
        insta::assert_json_snapshot!($name, $value, {
            ".meta.elapsed_ms" => "[elapsed]",
            ".meta.version" => "[version]",
        })
    };
}

#[test]
fn cli_tree_passes_clap_checks() {
    command(&registry()).debug_assert();
    command(&Registry::new()).debug_assert();
}

#[test]
fn cli_help_goldens() {
    for (name, args) in [
        ("help_root", &["--help"][..]),
        ("help_group_slice", &["slice", "--help"]),
        ("help_slice_list", &["slice", "list", "--help"]),
        ("help_queue_note", &["queue", "note", "--help"]),
        ("help_via_help_command", &["help", "slice", "show"]),
    ] {
        let r = run(args);
        assert_eq!(r.code, 0, "{name}: {r:?}");
        assert!(r.err.is_empty(), "{name}: {r:?}");
        insta::assert_snapshot!(name, r.out);
    }
}

#[test]
fn cli_help_lists_ops_and_hides_the_hook() {
    let help = run(&["--help"]).out;
    for word in [
        "status",
        "slice",
        "queue",
        "completions",
        "mcp",
        "--json",
        "--format",
        "--timings",
    ] {
        assert!(help.contains(word), "{word} missing from the root help");
    }
    assert!(!help.contains("hook"), "the hook command is hidden");
    // `--plan` belongs to ops whose effect is not Read.
    assert!(run(&["queue", "note", "--help"]).out.contains("--dry-run"));
    assert!(!run(&["slice", "list", "--help"]).out.contains("--plan"));
}

#[test]
fn cli_help_under_json_is_an_envelope() {
    let r = run(&["slice", "list", "--help", "--json"]);
    assert_eq!(r.code, 0);
    let env = r.envelope();
    assert_eq!(env["op"], "slice.list");
    assert_eq!(env["data_contract"], HELP_CONTRACT);
    assert_eq!(env["data"]["command"], "caster slice list");
    assert!(
        env["data"]["text"]
            .as_str()
            .unwrap()
            .contains("Usage: caster slice list")
    );
    assert_envelope_snapshot!("envelope_help", env);
    let help_schema = caster_contracts::schema::schema(HELP_CONTRACT).expect("the help schema");
    assert!(jsonschema::is_valid(help_schema.as_value(), &env["data"]));
    assert!(caster_contracts::schema::schema(COMPLETIONS_CONTRACT).is_some());

    let env = run(&["--json", "--help"]).envelope();
    assert_eq!(env["op"], "");
    assert_eq!(env["data"]["command"], "caster");
}

#[test]
fn cli_envelope_goldens_per_exit_code() {
    let cases: &[(&str, &[&str], u8)] = &[
        ("envelope_exit_0_ok", &["status", "--card", "--json"], 0),
        (
            "envelope_exit_1_internal",
            &["measure", "cost", "x", "--compare", "--json"],
            1,
        ),
        (
            "envelope_exit_2_usage_from_clap",
            &["slice", "list", "--bogus", "--json"],
            2,
        ),
        (
            "envelope_exit_2_usage_from_the_op",
            &["measure", "cost", "x", "--json"],
            2,
        ),
        ("envelope_exit_2_missing_argument", &["slice", "show", "--json"], 2),
        ("envelope_exit_2_unknown_command", &["--json", "nope"], 2),
        ("envelope_exit_2_needs_subcommand", &["slice", "--json"], 2),
        ("envelope_exit_3_refused", &["push", "--json"], 3),
        ("envelope_exit_4_not_found", &["slice", "show", "G9-S9", "--json"], 4),
        ("envelope_exit_5_precondition", &["gate", "run", "--json"], 5),
        ("envelope_exit_6_owner", &["hold", "--json"], 6),
        ("envelope_exit_7_provider", &["quota", "--json"], 7),
        ("envelope_exit_10_findings", &["brief", "lint", "G1-S1", "--json"], 10),
    ];
    for (name, args, code) in cases {
        let r = run(args);
        assert_eq!(r.code, *code, "{name}: {r:?}");
        let env = r.envelope();
        if let Some(e) = env.get("error") {
            let code_name = e["code"].as_str().unwrap();
            let expected = ErrorCode::from_name(code_name).expect("a known error code").exit_code();
            assert_eq!(expected, *code, "{name}: the exit code is the error code's");
        }
        assert_envelope_snapshot!(*name, env);
    }
}

#[test]
fn cli_text_mode_prints_text_and_errors_on_stderr() {
    let r = run(&["slice", "list"]);
    assert_eq!(
        (r.code, r.out.as_str(), r.err.as_str()),
        (0, "G1-S1 merged\nG1-S2 built\nG2-S1 planned\n", "")
    );

    let r = run(&["slice", "show", "G9-S9"]);
    assert_eq!(r.code, 4);
    assert!(r.out.is_empty());
    assert_eq!(r.err, "error[NOT_FOUND]: no slice G9-S9\n  run: caster slice list\n");

    let r = run(&["quota"]);
    assert_eq!(r.code, 7);
    assert_eq!(
        r.err,
        "error[PROVIDER_UNAVAILABLE]: request failed: timeout\n  retry after 60 s\n"
    );

    let r = run(&["slice", "list", "--bogus"]);
    assert_eq!(r.code, 2);
    assert!(r.out.is_empty() && r.err.contains("--bogus"), "{r:?}");

    let r = run(&["slice"]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("Usage: caster slice"), "{r:?}");

    let r = run(&["brief", "lint", "G1-S1"]);
    assert_eq!((r.code, r.out.as_str()), (10, "G1-S1 BR003 no acceptance block\n"));
}

#[test]
fn cli_format_jsonl_prints_one_envelope_per_item() {
    let r = run(&["slice", "list", "--format", "jsonl"]);
    assert_eq!(r.code, 0);
    let lines: Vec<Value> = r.out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    for (line, id) in lines.iter().zip(["G1-S1", "G1-S2", "G2-S1"]) {
        assert_matches_envelope_schema(line);
        assert_eq!(
            line["data"]["rows"],
            json!([{"id": id, "stage": line["data"]["rows"][0]["stage"]}])
        );
        assert_eq!(line["data"]["next_cursor"], Value::Null);
    }
    // A failure, or data without one list, is one envelope.
    let r = run(&["slice", "show", "G9-S9", "--format=jsonl"]);
    assert_eq!((r.code, r.out.lines().count()), (4, 1));
    let r = run(&["status", "--format", "jsonl"]);
    assert_eq!(r.out.lines().count(), 1, "{r:?}");
    // An empty list is one envelope too.
    let r = run(&["slice", "list", "--limit", "0", "--format", "jsonl"]);
    assert_eq!(r.out.lines().count(), 1, "{r:?}");
}

#[test]
fn cli_format_md_reaches_the_op() {
    let r = run(&["slice", "list", "--format", "md"]);
    assert_eq!(
        r.out,
        "| ID | Stage |\n|---|---|\n| G1-S1 | merged |\n| G1-S2 | built |\n| G2-S1 | planned |\n"
    );
    // --json wins over a text format.
    let r = run(&["slice", "list", "--format", "md", "--json"]);
    assert_eq!(r.envelope()["data"]["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn cli_plan_is_offered_where_the_effect_is_not_read() {
    let r = run(&["queue", "note", "remember", "--plan", "--json"]);
    assert_eq!(r.envelope()["data"], json!({"line": "remember", "planned": true}));
    let r = run(&["queue", "note", "remember", "--dry-run"]);
    assert_eq!(r.out, "would add: remember\n");
    let r = run(&["queue", "note", "remember"]);
    assert_eq!(r.out, "added: remember\n");
    let r = run(&["slice", "list", "--plan", "--json"]);
    assert_eq!(r.code, 2);
    assert_eq!(r.envelope()["error"]["code"], "USAGE");
}

#[test]
fn cli_global_flags_reach_the_context_from_any_position() {
    let seen = RefCell::new(Vec::new());
    let make_ctx = |o: &GlobalOpts| {
        seen.borrow_mut().push(o.clone());
        Ok(project_ctx())
    };
    let a = run_with_ctx(&["--json", "-C", "sub", "status", "--quiet", "--yes"], &make_ctx);
    let b = run_with_ctx(&["status", "--project=sub", "--json", "--quiet", "--yes"], &make_ctx);
    assert_eq!((a.code, b.code), (0, 0));
    let seen = seen.into_inner();
    assert_eq!(seen[0], seen[1]);
    let o = &seen[0];
    assert!(o.json && o.quiet && o.yes && !o.plan && !o.timings && !o.no_color);
    assert_eq!(o.format, Format::Json);
    assert_eq!(o.project.as_deref(), Some(Path::new("sub")));

    let seen = RefCell::new(None);
    let make_ctx = |o: &GlobalOpts| {
        *seen.borrow_mut() = Some(o.clone());
        Ok(project_ctx())
    };
    run_with_ctx(
        &[
            "status",
            "--config",
            "u.toml",
            "--no-color",
            "--contract",
            "1",
            "--format",
            "jsonl",
        ],
        &make_ctx,
    );
    let o = seen.into_inner().unwrap();
    assert_eq!(o.config.as_deref(), Some(Path::new("u.toml")));
    assert!(o.no_color && o.json);
    assert_eq!((o.format, o.contract), (Format::Jsonl, Some(1)));

    // The op renders with the command line's flags, whatever the context builder set.
    assert_eq!(run(&["status", "--quiet"]).out, "acme-api\n");
}

/// The tree reads global options before an op's words as the policy does (`caster_op::GLOBAL_FLAGS`, R-REV-01): a
/// value-taking option takes the next word whatever it spells (`--config status queue note` runs `queue note`),
/// `--opt=value` and a short option's attached value take none, and before the op a value that starts with `-`, a
/// value given to a switch, `--`, or an option no level takes is an error, never another op.
#[test]
fn cli_global_options_take_their_value_before_the_op() {
    let leaf = |args: &[&str]| -> Result<Vec<String>, clap::error::ErrorKind> {
        let argv = std::iter::once("caster").chain(args.iter().copied());
        let m = command(&registry()).try_get_matches_from(argv).map_err(|e| e.kind())?;
        let mut path = Vec::new();
        let mut cur = &m;
        while let Some((name, sub)) = cur.subcommand() {
            path.push(name.to_string());
            cur = sub;
        }
        Ok(path)
    };
    let queue_note = Ok(vec!["queue".to_string(), "note".to_string()]);
    for args in [
        &["--config", "status", "queue", "note", "x"][..],
        &["--config=status", "queue", "note", "x"],
        &["--project", "status", "queue", "note", "x"],
        &["--project=status", "queue", "note", "x"],
        &["-C", "status", "queue", "note", "x"],
        &["-Cstatus", "queue", "note", "x"],
        &["-C=status", "queue", "note", "x"],
        &["--format", "json", "queue", "note", "x"],
        &["--format=json", "queue", "note", "x"],
        &["--contract", "1", "queue", "note", "x"],
        &["--contract=1", "queue", "note", "x"],
        &[
            "--json",
            "--yes",
            "--quiet",
            "--no-color",
            "--timings",
            "queue",
            "note",
            "x",
        ],
        &["queue", "--config", "status", "note", "x"],
        &["queue", "-C", "status", "note", "x"],
        &["--config", "-", "queue", "note", "x"],
    ] {
        assert_eq!(leaf(args), queue_note, "{args:?}");
    }
    assert_eq!(leaf(&["--config", "queue", "status"]), Ok(vec!["status".to_string()]));
    use clap::error::ErrorKind;
    for (args, kind) in [
        (&["--config", "--json", "status"][..], ErrorKind::InvalidValue),
        (&["--config"], ErrorKind::InvalidValue),
        (&["-C", "-V", "status"], ErrorKind::InvalidValue),
        (&["--format", "status", "queue", "note", "x"], ErrorKind::InvalidValue),
        (
            &["--contract", "status", "queue", "note", "x"],
            ErrorKind::ValueValidation,
        ),
        (&["--json=status", "queue", "note", "x"], ErrorKind::TooManyValues),
        (&["--", "status"], ErrorKind::UnknownArgument),
        (&["--conf", "status", "queue", "note", "x"], ErrorKind::UnknownArgument),
        (&["--plan", "queue", "note", "x"], ErrorKind::UnknownArgument),
        (&["queue", "--plan", "note", "x"], ErrorKind::UnknownArgument),
        (&["-hC", "status", "queue", "note", "x"], ErrorKind::DisplayHelp),
    ] {
        assert_eq!(leaf(args), Err(kind), "{args:?}");
    }
}

#[test]
fn cli_context_errors_are_envelopes() {
    let invalid = |_: &GlobalOpts| {
        Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "caster.toml: unknown key `gaet`",
        ))
    };
    let r = run_with_ctx(&["status", "--json"], &invalid);
    assert_eq!(r.code, 10);
    let env = r.envelope();
    assert_eq!(
        (env["op"].as_str(), env["error"]["code"].as_str()),
        (Some("status"), Some("CONFIG_INVALID"))
    );

    // Outside a project, an op that needs one says so.
    let r = run_with_ctx(&["status", "--json"], &|_| Ok(fakes::ctx(Path::new("."))));
    assert_eq!(r.code, 4);
    assert_eq!(r.envelope()["error"]["code"], "CONFIG_MISSING");
}

#[test]
fn cli_warnings_with_a_code_reach_the_envelope() {
    let env = run(&["status", "--json"]).envelope();
    assert_eq!(
        env["warnings"],
        json!([{"code": "W_STALE_WORKTREE", "message": "2 merged worktrees"}])
    );
    // The data keeps every warning, coded or not.
    assert_eq!(env["data"]["warnings"].as_array().unwrap().len(), 2);
    assert_eq!(env["meta"]["project"], "acme-api");
}

#[test]
fn cli_contract_selects_a_served_major() {
    assert_eq!(run(&["status", "--contract", "1", "--json"]).code, 0);
    let r = run(&["status", "--contract", "2", "--json"]);
    assert_eq!(r.code, 2);
    let env = r.envelope();
    assert_eq!(env["error"]["code"], "CONTRACT_UNSUPPORTED");
    assert_eq!(env["error"]["remediation"]["command"], "caster status --json");
    assert_eq!(run(&["status", "--contract", "0", "--json"]).code, 2);
}

#[test]
fn cli_timings_go_to_stderr() {
    let r = run(&["status", "--json", "--timings"]);
    assert_eq!(r.code, 0);
    r.envelope();
    let line = r.err.trim_end();
    assert!(
        line.starts_with("timings: parse ") && line.contains(", context ") && line.contains(", total "),
        "{line}"
    );
    assert_eq!(r.err.lines().count(), 1);
    assert!(run(&["status", "--json"]).err.is_empty());
}

#[test]
fn cli_completions_for_each_shell() {
    let reg = registry();
    for shell in [
        caster_op::clap::ValueEnum::from_str("bash", true),
        caster_op::clap::ValueEnum::from_str("zsh", true),
        caster_op::clap::ValueEnum::from_str("fish", true),
        caster_op::clap::ValueEnum::from_str("powershell", true),
        caster_op::clap::ValueEnum::from_str("elvish", true),
    ] {
        let shell: clap_complete::Shell = shell.unwrap();
        let script = completions(&reg, shell);
        assert!(
            script.contains("caster") && script.contains("slice") && script.contains("queue"),
            "{shell}"
        );
    }
    let r = run(&["completions", "bash"]);
    assert_eq!(r.code, 0);
    assert_eq!(r.out, completions(&reg, clap_complete::Shell::Bash));

    let r = run(&["completions", "zsh", "--json"]);
    let env = r.envelope();
    assert_eq!(
        (env["op"].as_str(), env["data_contract"].as_str()),
        (Some("completions"), Some(COMPLETIONS_CONTRACT))
    );
    assert_eq!(env["data"]["shell"], "zsh");

    let r = run(&["completions", "tcsh", "--json"]);
    assert_eq!(r.code, 2);
    assert_eq!(r.envelope()["error"]["code"], "USAGE");
}

#[test]
fn cli_version_flag() {
    let r = run(&["--version"]);
    assert_eq!((r.code, r.out.as_str()), (0, format!("caster {VERSION}\n").as_str()));
    let env = run(&["--version", "--json"]).envelope();
    assert_eq!(env["op"], "version");
    assert_eq!(env["data"]["version"], VERSION);
    assert_eq!(env["data"]["contract"], "caster/1");
}

#[test]
fn cli_binary_dispatched_commands_need_no_global_flag_first() {
    for args in [&["--json", "hook", "PreToolUse"][..], &["--json", "mcp", "serve"]] {
        let r = run(args);
        assert_eq!(r.code, 2, "{args:?}");
        let env = r.envelope();
        assert!(
            env["error"]["message"]
                .as_str()
                .unwrap()
                .contains("dispatched by the binary"),
            "{env}"
        );
    }
}

#[test]
fn caster_cockpit_is_an_unknown_command() {
    let r = run(&["cockpit"]);
    assert_eq!(r.code, 2, "{r:?}");
    assert!(r.err.contains("unrecognized subcommand 'cockpit'"), "{r:?}");
    assert!(!run(&["--help"]).out.contains("cockpit"));
}

#[test]
fn cli_panicking_op_is_an_internal_error() {
    let r = run(&["measure", "cost", "x", "--compare"]);
    assert_eq!(r.code, 1);
    assert!(
        r.err
            .starts_with("error[INTERNAL]: `caster measure cost` stopped on an internal error"),
        "{r:?}"
    );
}

#[test]
fn cli_and_json_paths_give_the_same_data() {
    let reg = registry();
    let ctx = project_ctx();
    for (args, op, input) in [
        (&["status", "--card"][..], "status", json!({"card": true})),
        (&["slice", "list", "--limit", "2"], "slice.list", json!({"limit": 2})),
        (&["slice", "show", "G1-S1"], "slice.show", json!({"id": "G1-S1"})),
        (&["queue", "note", "a note"], "queue.note", json!({"text": "a note"})),
        (&["brief", "lint", "--all"], "brief.lint", json!({"all": true})),
    ] {
        let mut argv = args.to_vec();
        argv.push("--json");
        let cli = run(&argv).envelope();
        let json_path = reg.run_json(&ctx, op, input).unwrap();
        assert_eq!(cli["data"], json_path.json, "{args:?}");
        assert_eq!(cli["op"], op);
    }
}

#[test]
fn cli_envelope_carries_data_or_error() {
    let reg = registry();
    let entry = reg.get("slice.list").unwrap();
    let ok = envelope(
        entry,
        Ok(Rendered {
            json: json!({"rows": [], "warnings": ["W_OVERLAP touches src/**"]}),
            text: String::new(),
            warnings: vec![Warning::new("W_OVERLAP", "touches src/**")],
            data_contract: None,
        }),
        Meta::new("9.9.9", Some("p".into()), 5),
    );
    assert!(ok.ok && ok.error.is_none());
    assert_eq!(
        (ok.op.as_str(), ok.data_contract.as_str()),
        ("slice.list", "caster.slice.list/1")
    );
    assert_eq!(ok.warnings.len(), 1);
    assert_eq!(
        (ok.warnings[0].code.as_str(), ok.warnings[0].message.as_str()),
        ("W_OVERLAP", "touches src/**")
    );
    let failed = envelope(entry, Err(CasterError::new(ErrorCode::NotFound, "x")), Meta::default());
    assert!(!failed.ok && failed.data.is_none());
    assert_eq!(failed.error.unwrap().code, ErrorCode::NotFound);
}
