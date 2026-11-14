//! The spawned hook's latency budget (architecture §10.4): one `caster hook pre-tool-use` for a lane's Bash call,
//! spawned 200 times as Claude Code spawns it, must have a p95 under 50 ms on a local machine and under 150 ms on
//! CI runners.
//!
//! The 50 ms budget is the optimised binary's: `cargo test -p caster --release --locked --test hook_latency`
//! asserts it, and that command is a separate gate step (the release-candidate check of build plan §3 I2b; the
//! nightly CI job runs it on a Windows runner and keeps the trend). A debug build (the
//! default `cargo test`) is held to the CI budget, since an unoptimised binary on a busy machine says little about
//! the shipped one; the measured numbers are printed either way, for the trend.

mod common;

use caster_testkit::FixtureRepo;
use common::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RUNS: usize = 200;
const WARMUP: usize = 10;
const LANE_AGENT: &str = "a3f9c2e1b07d44a51";

/// The budget this build is held to, in milliseconds, and why.
///
/// A CI runner is recognised by `GITHUB_ACTIONS` alone. `CI` cannot serve: every acceptance run sets `CI=true` on
/// the builder's own machine (so insta refuses new snapshots), and that run is a local one.
fn budget() -> (u64, &'static str) {
    if std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| !v.is_empty() && v != "false") {
        (150, "CI runner")
    } else if cfg!(debug_assertions) {
        (150, "debug build (the 50 ms budget is asserted with --release)")
    } else {
        (50, "local, optimised")
    }
}

/// The p-th percentile of sorted durations (nearest rank).
fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

#[test]
fn hook_latency_pre_tool_use_p95_is_within_budget() {
    let cfg = format!(
        "schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[git]\nrequire_private = false\n\n[gate]\nverify = \"{VERIFY}\"\n"
    );
    let w = World::new(FixtureRepo::new("main").config(&cfg));
    let stdin = fill(
        &fixture("hooks/pre-tool-use.bash.json"),
        &[
            ("scratch", &fwd(w.scratch())),
            ("lane", &fwd(w.root())),
            ("agent", LANE_AGENT),
        ],
    );
    // A known project, a lane's ordinary command: the policy allows it with no answer at all.
    assert_eq!(w.hook("pre-tool-use", &stdin), serde_json::Value::Null);

    let env = w.base_env();
    let spawn_once = || -> Duration {
        let mut cmd = Command::new(caster_bin());
        cmd.env_clear().current_dir(w.root()).args(["hook", "pre-tool-use"]);
        for (k, v) in &env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let start = Instant::now();
        let mut child = cmd.spawn().expect("caster hook spawns");
        {
            use std::io::Write;
            let mut input = child.stdin.take().expect("stdin is piped");
            input.write_all(stdin.as_bytes()).expect("write the hook input");
        }
        let out = child.wait_with_output().expect("caster hook ends");
        let took = start.elapsed();
        assert!(out.status.success(), "hooks always exit 0");
        took
    };
    for _ in 0..WARMUP {
        spawn_once();
    }
    let mut times: Vec<Duration> = (0..RUNS).map(|_| spawn_once()).collect();
    times.sort();
    let p50 = percentile(&times, 50.0);
    let p95 = percentile(&times, 95.0);
    let (limit, why) = budget();
    println!(
        "caster hook pre-tool-use over {RUNS} spawns: p50 {} ms, p95 {} ms, max {} ms; budget {limit} ms ({why})",
        p50.as_millis(),
        p95.as_millis(),
        times[RUNS - 1].as_millis()
    );
    assert!(
        p95 < Duration::from_millis(limit),
        "p95 {} ms is over the {limit} ms budget ({why})",
        p95.as_millis()
    );
}

#[test]
fn hook_latency_percentile_is_nearest_rank() {
    let d: Vec<Duration> = (1..=200).map(Duration::from_millis).collect();
    assert_eq!(percentile(&d, 95.0), Duration::from_millis(190));
    assert_eq!(percentile(&d, 50.0), Duration::from_millis(100));
    assert_eq!(percentile(&d[..1], 95.0), Duration::from_millis(1));
}
