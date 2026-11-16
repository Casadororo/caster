//! The compact text form of every op output of this crate (architecture §8.1: one fact per line; agents use
//! `--json`), as one golden over fixed values.

use caster_contracts::flow::{
    AcceptanceCheck, AcceptanceKind, AcceptanceResult, AcceptanceRun, BriefCommitOutput, BriefLint, BriefLintRow,
    BriefMode, BriefNewOutput, GateInstallOutput, GateLast, GateMode, GateRecord, GateResult, GateRunOutput,
    LaneCleanOutput, LaneCommitOutput, LanePlan, LaneSetupOutput, LintFinding, StepTiming, WorkflowKind,
    WorkflowRender,
};
use caster_contracts::report::{Accepted, LaneReport, LaneReportOutput, LaneShow};
use caster_contracts::state::{LaneInfo, LaneList};
use caster_flow::Out;
use caster_op::{RenderOpts, RenderText};
use chrono::{DateTime, Utc};

const TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const SHA: &str = "9c1e2d4a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e";

fn ts() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-11-01T14:02:11Z")
        .unwrap()
        .with_timezone(&Utc)
}

fn record(result: GateResult, mode: GateMode, dirty: bool) -> GateRecord {
    let mut r = GateRecord::default();
    r.result = result;
    r.tree = TREE.into();
    r.mode = mode;
    r.seconds = 192;
    r.ts = ts();
    r.verify_sha8 = "f478cd01".into();
    r.dirty = dirty;
    r
}

fn step(name: &str, seconds: f64, ok: bool) -> StepTiming {
    let mut s = StepTiming::default();
    s.name = name.into();
    s.seconds = seconds;
    s.ok = ok;
    s
}

fn check(line: u32, text: &str) -> AcceptanceCheck {
    let mut c = AcceptanceCheck::default();
    c.kind = AcceptanceKind::Run;
    c.line = line;
    c.text = text.into();
    c
}

fn section<T>(out: &mut String, title: &str, v: T)
where
    Out<T>: RenderText,
{
    out.push_str(&format!("== {title}\n"));
    Out(v).render_text(out, &RenderOpts::default());
}

#[test]
fn flow_text_renderings() {
    let mut s = String::new();

    let mut v = BriefNewOutput::default();
    v.id = "G1-S2".into();
    v.path = "docs/process/briefs/G1-S2.md".into();
    v.mode = BriefMode::Spike;
    v.executor = "claude".into();
    section(&mut s, "brief new", v);

    let mut ok = BriefLintRow::default();
    ok.id = "G1-S1".into();
    ok.path = "docs/process/briefs/G1-S1.md".into();
    ok.words = 212;
    let mut bad = BriefLintRow::default();
    bad.id = "G1-S2".into();
    bad.path = "docs/process/briefs/G1-S2.md".into();
    bad.findings = vec![
        LintFinding::new("BR004", "the acceptance block has no `run:` line", Some(14)),
        LintFinding::new("BR001", "required section `## Effort` is missing", None),
    ];
    let mut v = BriefLint::default();
    v.briefs = vec![ok, bad];
    section(&mut s, "brief lint", v);

    let mut v = BriefCommitOutput::default();
    v.ids = vec!["G1-S2".into()];
    v.sha = SHA.into();
    v.subject = "Brief G1-S2: parse the config".into();
    section(&mut s, "brief commit", v);

    let mut v = LanePlan::default();
    v.id = "G1-S2".into();
    v.agent = "caster:lane".into();
    v.prompt = "Slice G1-S2. Brief docs/process/briefs/G1-S2.md (sha 9c1e2d4).\n\nFollow your lane contract.\n".into();
    v.base = SHA.into();
    v.picks = vec![TREE.into()];
    v.brief_path = "docs/process/briefs/G1-S2.md".into();
    v.brief_commit = SHA.into();
    v.warnings = vec!["W_OVERLAP: the touches of G1-S2 overlap the running lane G1-S3: src/** ~ src/a.rs".into()];
    section(&mut s, "lane plan", v);

    let mut v = LaneSetupOutput::default();
    v.dir = "/w/lane-g1-s2".into();
    v.id = Some("G1-S2".into());
    v.steps = vec![step("cargo fetch", 3.2, true)];
    v.linked = vec!["cache/store".into()];
    v.copied = vec!["target".into()];
    v.warnings = vec!["lane.link_dirs: 2 file(s) of cache/store could not be hard-linked".into()];
    section(&mut s, "lane setup", v);

    let mut v = LaneCommitOutput::default();
    v.id = "G1-S2".into();
    v.sha = SHA.into();
    v.subject = "G1-S2: parse the config".into();
    v.gate = Some(record(GateResult::Pass, GateMode::Full, false));
    section(&mut s, "lane commit", v);

    let mut rep = LaneReport::default();
    rep.slice = "G1-S2".into();
    rep.sha = "9c1e2d4".into();
    rep.accepted = Accepted::Partly;
    rep.changed = vec!["src/parser.rs (+212 -18)".into()];
    rep.gate = "passed full 3m12s".into();
    let mut v = LaneReportOutput::default();
    v.id = "G1-S2".into();
    v.report = rep.clone();
    v.recorded = true;
    v.problems = vec!["unknown key `Mood` ignored".into()];
    section(&mut s, "lane report", v);

    let mut v = LaneShow::default();
    v.id = "G1-S2".into();
    v.report = Some(rep);
    v.recorded_at = Some(ts());
    section(&mut s, "lane show", v);
    let mut v = LaneShow::default();
    v.id = "G1-S9".into();
    section(&mut s, "lane show (none)", v);

    let mut lane = LaneInfo::default();
    lane.id = Some("G1-S2".into());
    lane.state = "running".into();
    lane.branch = Some("worktree-agent-g1-s2".into());
    lane.worktree = Some("/w/lane-g1-s2".into());
    let mut v = LaneList::default();
    v.lanes = vec![lane, LaneInfo::default()];
    section(&mut s, "lane list", v);

    let mut v = LaneCleanOutput::default();
    v.removed = vec!["/w/lane-g1-s1".into()];
    v.kept = vec!["/w/lane-g1-s2".into()];
    section(&mut s, "lane clean", v);

    let mut v = GateRunOutput::default();
    v.record = Some(record(GateResult::Pass, GateMode::Full, true));
    v.steps = vec![step("cargo build", 41.0, true), step("cargo test", 151.0, true)];
    v.explain = vec!["mode: full (--full)".into()];
    v.log = Some("/w/.git/caster/gate/r1.log".into());
    section(&mut s, "gate run", v);
    let mut v = GateRunOutput::default();
    v.run = Some("20261101T140211Z-1-0".into());
    section(&mut s, "gate run (running)", v);

    let mut v = GateLast::default();
    v.tree = TREE.into();
    v.record = Some(record(GateResult::Fail, GateMode::Fast, false));
    section(&mut s, "gate last", v);
    let mut v = GateLast::default();
    v.tree = TREE.into();
    section(&mut s, "gate last (none)", v);

    let mut v = GateInstallOutput::default();
    v.hooks = vec!["pre-commit".into(), "pre-push".into(), "post-checkout".into()];
    v.chained = vec![".husky/_".into()];
    v.lfs = true;
    v.ok = true;
    section(&mut s, "gate install", v);
    let mut v = GateInstallOutput::default();
    v.hooks = vec!["pre-commit".into()];
    v.findings = vec!["pre-commit is missing: run caster gate install".into()];
    section(&mut s, "gate check", v);

    let mut ok_run = AcceptanceRun::default();
    ok_run.check = check(14, "cargo test -p parser");
    ok_run.exit = Some(0);
    ok_run.seconds = 12.5;
    ok_run.ok = true;
    let mut failed = AcceptanceRun::default();
    failed.check = check(15, "./scripts/bench --quick");
    failed.exit = Some(1);
    failed.seconds = 3.0;
    failed.tail = "exit 1\np95 61 ms over the bar".into();
    let mut refused = AcceptanceRun::default();
    refused.check = check(16, "curl https://example.invalid");
    refused.denied = Some("BR009: the line uses the network (curl)".into());
    let mut v = AcceptanceResult::default();
    v.id = "G1-S2".into();
    v.brief_commit = SHA.into();
    v.runs = vec![ok_run, failed, refused];
    section(&mut s, "accept", v);

    let mut v = WorkflowRender::default();
    v.kind = WorkflowKind::ReviewFix;
    v.ids = vec!["G1-S1".into(), "G1-S2".into()];
    v.out = Some("build/wf/review.js".into());
    section(&mut s, "workflow render", v);

    insta::assert_snapshot!("flow_text_renderings", s);
}

/// `brief lint` and `lane show` colour through the CLI palette when colour is on, and the coloured text is the
/// plain text plus palette sequences that `terminal_safe` keeps; `lane clean` lists the build caches it removes.
#[test]
fn flow_brief_lint_and_lane_show_colour_through_the_palette() {
    let paint = |o: &dyn Fn(&mut String, &RenderOpts)| {
        let mut plain = String::new();
        o(&mut plain, &RenderOpts::default());
        let mut colour = RenderOpts::default();
        colour.color = true;
        let mut painted = String::new();
        o(&mut painted, &colour);
        (plain, painted)
    };
    let esc = char::from(0x1b);
    let strip = |s: &str| strip_sgr(s);

    let mut bad = BriefLintRow::default();
    bad.id = "G1-S2".into();
    bad.path = "docs/process/briefs/G1-S2.md".into();
    bad.findings = vec![LintFinding::new("BR004", "no `run:` line", Some(14))];
    let mut lint = BriefLint::default();
    lint.briefs = vec![bad];
    let (plain, painted) = paint(&|out, opts| Out(lint.clone()).render_text(out, opts));
    assert!(!plain.contains(esc), "{plain}");
    assert_eq!(strip(&painted), plain);
    assert!(
        painted.contains(&format!("{esc}[31m1 finding(s){esc}[0m")),
        "red count: {painted:?}"
    );
    assert!(
        painted.contains(&format!("{esc}[33mBR004{esc}[0m")),
        "accent rule: {painted:?}"
    );
    let mut colour = RenderOpts::default();
    colour.color = true;
    let safe = caster_op::render(&Out(lint.clone()), &colour).unwrap().text;
    assert_eq!(safe, painted, "terminal_safe keeps the palette's sequences");

    let mut rep = LaneReport::default();
    rep.slice = "G1-S2".into();
    rep.sha = "9c1e2d4".into();
    rep.accepted = Accepted::No;
    rep.gate = "failed clippy".into();
    let mut show = LaneShow::default();
    show.id = "G1-S2".into();
    show.report = Some(rep);
    show.recorded_at = Some(ts());
    let (plain, painted) = paint(&|out, opts| Out(show.clone()).render_text(out, opts));
    assert!(!plain.contains(esc), "{plain}");
    assert_eq!(strip(&painted), plain);
    assert!(
        painted.contains(&format!("{esc}[1mG1-S2{esc}[0m")),
        "strong slice: {painted:?}"
    );
    assert!(
        painted.contains(&format!("{esc}[31mno{esc}[0m")),
        "red verdict: {painted:?}"
    );
    assert!(
        painted.contains(&format!("{esc}[31mfailed clippy{esc}[0m")),
        "red gate: {painted:?}"
    );
    let safe = caster_op::render(&Out(show.clone()), &colour).unwrap().text;
    assert_eq!(safe, painted, "terminal_safe keeps the palette's sequences");

    let mut cache = caster_contracts::flow::BuildCache::default();
    cache.id = "G1-S1".into();
    cache.path = "/w/build/G1-S1".into();
    cache.bytes = 8 * 1024 * 1024 * 1024;
    let mut clean = LaneCleanOutput::default();
    clean.caches = vec![cache];
    clean.cache_bytes = 8 * 1024 * 1024 * 1024;
    let (plain, _) = paint(&|out, opts| Out(clean.clone()).render_text(out, opts));
    assert_eq!(
        plain,
        "no lane worktrees\ncache /w/build/G1-S1 (G1-S1): 8.0 GB\n1 build cache(s) of merged slices, 8.0 GB\n"
    );
}

/// `s` without its SGR sequences (`ESC [ digits m`).
fn strip_sgr(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == char::from(0x1b) && chars.peek() == Some(&'[') {
            for d in chars.by_ref() {
                if d == 'm' {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}
