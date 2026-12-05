use super::*;
use caster_contracts::engine::{StepAgent, StepCost};

#[test]
fn acceptance_plan_lists_every_stage_and_the_caps() {
    let text = plan();
    for st in STAGES {
        assert!(text.contains(st.name), "{}: {text}", st.id);
    }
    assert!(text.contains("smoke") && text.contains("(built)"), "{text}");
    assert!(text.contains("not built: A5"), "{text}");
    assert!(!text.contains("not built: A2"), "{text}");
    assert!(text.contains("waits for: SP18.a"), "{text}");
    assert!(
        text.contains("max_agents = 2") && text.contains("stall_min = 5"),
        "{text}"
    );
    assert!(text.contains("starts nothing"), "{text}");
}

#[test]
fn acceptance_stage_lists_parse_in_run_order() {
    assert_eq!(parse_stages("0-4").unwrap(), ["0", "1", "2", "3", "4"]);
    assert_eq!(parse_stages("2, 0,1").unwrap(), ["0", "1", "2"]);
    assert_eq!(parse_stages(" smoke ").unwrap(), ["smoke"]);
    assert_eq!(parse_stages("3-3,3").unwrap(), ["3"]);
    // The smoke stage leaves its project held: it runs alone.
    for bad in ["", "9", "4-1", "a-b", "x", "0-9", "smoke,1", "0-4,smoke"] {
        assert!(parse_stages(bad).is_err(), "{bad}");
    }
}

fn step(agent: bool, usd: Option<f64>, resumes: u32) -> StepRecord {
    let mut s = StepRecord::default();
    if agent {
        s.agent = Some(StepAgent::default());
    }
    s.cost = usd.map(|u| {
        let mut c = StepCost::default();
        c.usd_estimate = u;
        c
    });
    s.stalls = resumes;
    s.limit_cuts = resumes;
    s
}

#[test]
fn acceptance_usage_counts_agent_runs_and_resumes() {
    let steps = [
        step(true, Some(0.5), 0),
        step(true, Some(0.25), 1),
        step(false, None, 3),
    ];
    let (runs, usd) = usage(&steps);
    assert_eq!(runs, 1 + 3, "a resume is a run; a mechanical step is none");
    assert!((usd - 0.75).abs() < 1e-9);
}

#[test]
fn acceptance_caps_stop_at_the_cap_and_requests_at_80_percent() {
    let inv = Invocation {
        hours: 1.0,
        max_steps: 10,
        budget_usd: 10.0,
        ..Invocation::default()
    };
    assert_eq!(cap_reached(&inv, Duration::from_secs(60), 1.0), None);
    let late = cap_reached(&inv, Duration::from_secs(3600), 1.0).unwrap();
    assert_eq!(late.0, StopReason::Deadline);
    assert_eq!(
        cap_reached(&inv, Duration::from_secs(2900), REQUEST_SHARE).map(|c| c.0),
        Some(StopReason::Deadline)
    );
    let busy = Invocation { runs: 8, ..inv.clone() };
    assert_eq!(cap_reached(&busy, Duration::ZERO, 1.0), None);
    assert_eq!(
        cap_reached(&busy, Duration::ZERO, REQUEST_SHARE).map(|c| c.0),
        Some(StopReason::Budget)
    );
    let spent = Invocation {
        usd: 10.0,
        ..inv.clone()
    };
    assert_eq!(
        cap_reached(&spent, Duration::ZERO, 1.0).map(|c| c.0),
        Some(StopReason::Budget)
    );
    let none = Invocation { hours: 0.0, ..inv };
    assert_eq!(
        cap_reached(&none, Duration::ZERO, 1.0).map(|c| c.0),
        Some(StopReason::Deadline),
        "--hours 0 stops before the first stage"
    );
}

#[test]
fn acceptance_caps_are_written_into_caster_toml_and_read_back() {
    let text = "schema = 1\n\n[project]\nid = \"demo\"\n\n[engine]\nmax_agents = 4\ncargo_jobs = 3\n\n\
                [roles.lane]\nmodel = \"opus\"\neffort = \"high\"\n";
    let out = with_caps(text).unwrap();
    let cfg: ProjectConfig = toml::from_str(&out).unwrap();
    assert_eq!(missing_caps(&cfg), Vec::<String>::new(), "{out}");
    assert_eq!(cfg.engine.cargo_jobs, 3, "other keys stay");
    assert_eq!(cfg.roles.lane.effort, None, "a capped role drops the model's effort");
    assert_eq!((cfg.roles.lane.max_turns, cfg.roles.lane.timeout_min), (60, 25));
    assert_eq!((cfg.roles.fixer.max_turns, cfg.roles.fixer.timeout_min), (40, 10));
    assert_eq!(cfg.roles.merger.escalate, None, "no role escalates past sonnet");
    let plain: ProjectConfig = toml::from_str(text).unwrap();
    let missing = missing_caps(&plain);
    assert!(
        missing.iter().any(|m| m.starts_with("[engine] max_agents")),
        "{missing:?}"
    );
    assert!(missing.iter().any(|m| m.starts_with("[roles.lane]")), "{missing:?}");
    assert!(missing.iter().any(|m| m.starts_with("[lane] stall_min")), "{missing:?}");
}

#[test]
fn acceptance_watchdog_acts_on_a_stale_heartbeat_the_deadline_or_the_budget() {
    let t = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
    let now = t("2026-12-05T12:00:00Z");
    let deadline = t("2026-12-05T13:00:00Z");
    let stale = Duration::from_secs(300);
    assert_eq!(watchdog_verdict(now, now, deadline, 1.0, 30.0, stale), None);
    let why = watchdog_verdict(now, t("2026-12-05T11:54:00Z"), deadline, 1.0, 30.0, stale).unwrap();
    assert!(why.contains("heartbeat"), "{why}");
    // The deadline is the harness's own for two more minutes.
    assert_eq!(
        watchdog_verdict(
            t("2026-12-05T13:01:00Z"),
            t("2026-12-05T13:01:00Z"),
            deadline,
            1.0,
            30.0,
            stale
        ),
        None
    );
    let why = watchdog_verdict(
        t("2026-12-05T13:03:00Z"),
        t("2026-12-05T13:03:00Z"),
        deadline,
        1.0,
        30.0,
        stale,
    )
    .unwrap();
    assert!(why.contains("deadline"), "{why}");
    let why = watchdog_verdict(now, now, deadline, 30.0, 30.0, stale).unwrap();
    assert!(why.contains("USD"), "{why}");
}

#[test]
fn acceptance_fake_engine_is_known_by_its_marker() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("fake");
    let real = dir.path().join("real");
    std::fs::write(&fake, [b"\x00\x01".as_slice(), FAKE_AGENTS_MARKER, b"\x02"].concat()).unwrap();
    std::fs::write(&real, b"\x00\x01CASTER_ENGINE\x02").unwrap();
    assert!(is_fake_engine(&fake));
    assert!(!is_fake_engine(&real));
    assert!(!is_fake_engine(&dir.path().join("missing")));
}
