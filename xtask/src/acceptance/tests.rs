use super::*;
use caster_contracts::engine::{StepAgent, StepCost};

#[test]
fn acceptance_plan_lists_every_stage_and_the_caps() {
    let text = plan();
    for st in STAGES {
        assert!(text.contains(st.name), "{}: {text}", st.id);
    }
    assert!(text.contains("smoke") && text.contains("(built)"), "{text}");
    assert!(text.contains("not built: cut B"), "{text}");
    assert!(
        !text.contains("not built: A2") && !text.contains("not built: A5"),
        "{text}"
    );
    assert!(text.contains("default stages: 0-5"), "{text}");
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
    assert_eq!(parse_stages(DEFAULT_STAGES).unwrap(), ["0", "1", "2", "3", "4", "5"]);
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

/// A run's record dir whose `bin/` holds an old build, and a new build to copy into it. `scripted` makes the run
/// scripted (its old engine a `fake-agents` one), `fake` the new engine a `fake-agents` one. The run had two
/// invocations and stage 1 passed in the second.
fn rebin_world(scripted: bool, fake: bool) -> (tempfile::TempDir, PathBuf, Record, Vec<(&'static str, PathBuf)>) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let build = tmp.path().join("build");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(&build).unwrap();
    let bytes = |age: &str, name: &str, fake: bool| {
        let mut b = format!("{age} {name}").into_bytes();
        if name == "caster-engine" && fake {
            b.extend_from_slice(FAKE_AGENTS_MARKER);
        }
        b
    };
    let mut rec = Record {
        stamp: "20261205T101500Z".into(),
        commit: "0ld".into(),
        scripted,
        ..Record::default()
    };
    let mut sources = Vec::new();
    for name in record::BINS {
        let old = record::bin(&dir, name);
        std::fs::write(&old, bytes("old", name, scripted)).unwrap();
        rec.bins.insert((*name).to_string(), record::file_sha256(&old).unwrap());
        let new = build.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&new, bytes("new", name, fake)).unwrap();
        sources.push((*name, new));
    }
    for n in 1..=2 {
        rec.invocation.push(Invocation {
            n,
            started: Some(Utc::now()),
            stop: Some(StopReason::Done),
            ..Invocation::default()
        });
    }
    rec.set_stage(StageRecord {
        id: "1".into(),
        status: "passed".into(),
        invocation: 2,
        ..StageRecord::default()
    });
    rec.save(&dir).unwrap();
    (tmp, dir, rec, sources)
}

/// A refused `--rebin` changed nothing: the old build in `bin/`, the record as it was, nothing staged.
fn assert_run_unchanged(dir: &Path, before: &Record) {
    for name in record::BINS {
        let held = std::fs::read(record::bin(dir, name)).unwrap();
        assert!(held.starts_with(b"old "), "bin/{name} was replaced");
    }
    assert_eq!(&Record::load(dir).unwrap(), before);
    for left in [REBIN_STAGED, "plugin"] {
        assert!(!dir.join(left).exists(), "{left} was written");
    }
    assert_nothing_aside(dir);
}

/// No dir a `--rebin` set aside is left.
fn assert_nothing_aside(dir: &Path) {
    let aside: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(REBIN_ASIDE))
        .collect();
    assert!(aside.is_empty(), "{aside:?}");
}

#[test]
fn acceptance_rebin_copies_the_build_and_records_a_new_entry() {
    let (_tmp, dir, mut rec, sources) = rebin_world(false, false);
    let old_bins = rec.bins.clone();
    let entry = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), true)).unwrap();
    for name in record::BINS {
        let held = std::fs::read(record::bin(&dir, name)).unwrap();
        assert!(held.starts_with(b"new "), "bin/{name} holds the new build");
        // What every invocation checks before it runs.
        assert_eq!(
            &record::file_sha256(&record::bin(&dir, name)).unwrap(),
            &rec.bins[*name]
        );
    }
    assert_ne!(rec.bins, old_bins);
    assert_eq!((entry.n, entry.from_invocation), (2, 3), "invocation 3 runs on build 2");
    assert_eq!((entry.commit.as_str(), entry.dirty), ("c0ffee", true));
    assert!(entry.at.is_some());
    assert_eq!(rec.binaries.len(), 2, "the run's first build is kept beside it");
    let first = &rec.binaries[0];
    assert_eq!((first.n, first.from_invocation, first.commit.as_str()), (1, 1, "0ld"));
    assert_eq!(first.bins, old_bins);
    assert_eq!(rec.binaries[1], entry);
    assert_eq!(rec.bins, entry.bins);
    assert_eq!(Record::load(&dir).unwrap(), rec, "the record is saved");
    assert!(dir.join("plugin").join(".claude-plugin").join("plugin.json").is_file());
    assert!(!dir.join(REBIN_STAGED).exists());
    assert_nothing_aside(&dir);
    let progress = std::fs::read_to_string(dir.join(record::PROGRESS_FILE)).unwrap();
    assert!(
        progress.contains("rebin: bin/ holds build 2 from c0ffee, with changes"),
        "{progress}"
    );

    // A second rebin adds a third build and keeps both earlier ones.
    rec.invocation.push(Invocation {
        n: 3,
        started: Some(Utc::now()),
        ..Invocation::default()
    });
    rec.set_stage(StageRecord {
        id: "2".into(),
        status: "passed".into(),
        invocation: 3,
        ..StageRecord::default()
    });
    let third = rebin(&dir, &mut rec, &sources, || Ok(false), ("beef".into(), false)).unwrap();
    assert_eq!((third.n, third.from_invocation), (3, 4));
    assert_eq!(rec.binaries.len(), 3);
    assert_eq!(rec.binaries[0].bins, old_bins);

    // The report lists the builds and the build each stage ran on.
    let report = report::write(&dir, &rec, None).unwrap();
    let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(report).unwrap()).unwrap();
    let builds = parsed["binaries"].as_array().unwrap();
    assert_eq!(builds.len(), 3);
    assert_eq!(builds[1]["commit"].as_str(), Some("c0ffee"));
    assert_eq!(builds[2]["from_invocation"].as_integer(), Some(4));
    let build_of = |id: &str| {
        parsed["stage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"].as_str() == Some(id))
            .and_then(|s| s["build"].as_integer())
    };
    assert_eq!(
        build_of("1"),
        Some(1),
        "stage 1 passed in invocation 2, on the first build"
    );
    assert_eq!(build_of("2"), Some(2), "stage 2 passed in invocation 3, on the second");
}

#[test]
fn acceptance_rebin_is_refused_while_a_heartbeat_is_fresh() {
    let (_tmp, dir, mut rec, sources) = rebin_world(false, false);
    let before = rec.clone();
    record::write_heartbeat(&dir, &Heartbeat::Beat(3, Utc::now()));
    let err = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap_err();
    let err = format!("{err:#}");
    assert!(
        err.contains("refusing --rebin") && err.contains("fresh heartbeat"),
        "{err}"
    );
    assert!(err.contains("invocation 3"), "{err}");
    assert_eq!(rec, before);
    assert_run_unchanged(&dir, &before);

    // A heartbeat past the watchdog's window, or an ended invocation's, lets it go.
    let stale = Utc::now() - chrono::Duration::seconds(i64::try_from(WATCHDOG_STALE_SECS).unwrap() + 5);
    record::write_heartbeat(&dir, &Heartbeat::Beat(3, stale));
    rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap();
    record::write_heartbeat(&dir, &Heartbeat::Done(3));
    rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap();
    assert_eq!(rec.binaries.len(), 3);
}

#[test]
fn acceptance_rebin_refuses_a_fake_agents_engine_for_a_real_run() {
    // A real run, and the engine to copy is a `fake-agents` build (a test build leaves one).
    let (_tmp, dir, mut rec, sources) = rebin_world(false, true);
    let before = rec.clone();
    let err = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap_err();
    let err = format!("{err:#}");
    assert!(
        err.contains("refusing --rebin") && err.contains("`fake-agents` engine") && err.contains("this run is real"),
        "{err}"
    );
    assert_run_unchanged(&dir, &before);

    // A scripted run's no-quota guarantee rests on its engine: a plain one is refused, a fake one taken.
    let (_tmp, dir, mut rec, sources) = rebin_world(true, false);
    let before = rec.clone();
    let err = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap_err();
    assert!(
        format!("{err:#}").contains("--scripted needs a `fake-agents` engine"),
        "{err:#}"
    );
    assert_run_unchanged(&dir, &before);
    let (_tmp, dir, mut rec, sources) = rebin_world(true, true);
    rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap();
    assert!(is_fake_engine(&record::bin(&dir, "caster-engine")));
}

#[test]
fn acceptance_rebin_is_refused_while_the_engine_runs() {
    let (_tmp, dir, mut rec, sources) = rebin_world(false, false);
    let before = rec.clone();
    let err = rebin(&dir, &mut rec, &sources, || Ok(true), ("c0ffee".into(), false)).unwrap_err();
    let err = format!("{err:#}");
    assert!(
        err.contains("is running") && err.contains("xtask acceptance stop"),
        "{err}"
    );
    assert_run_unchanged(&dir, &before);
    // An engine whose state cannot be read counts as running.
    let err = rebin(
        &dir,
        &mut rec,
        &sources,
        || Err(anyhow::anyhow!("no status")),
        ("c0ffee".into(), false),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("cannot tell"), "{err:#}");
    assert_run_unchanged(&dir, &before);
}

#[test]
fn acceptance_rebin_names_a_missing_binary() {
    let (_tmp, dir, mut rec, mut sources) = rebin_world(false, false);
    let before = rec.clone();
    sources.retain(|(n, _)| *n != "caster");
    let err = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap_err();
    assert!(format!("{err:#}").contains("no caster to copy"), "{err:#}");
    assert_run_unchanged(&dir, &before);
}

#[test]
fn acceptance_rebin_moves_the_old_build_back_when_the_record_cannot_be_saved() {
    let (_tmp, dir, mut rec, sources) = rebin_world(false, false);
    let before = rec.clone();
    // A dir where `run.toml`'s temp file goes: the save fails after the swap.
    let tmp = dir.join(format!("{}.tmp", record::RUN_FILE));
    std::fs::create_dir(&tmp).unwrap();
    let err = rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap_err();
    let err = format!("{err:#}");
    assert!(err.contains("cannot save run.toml; the run is unchanged"), "{err}");
    assert_eq!(rec, before, "the record in memory is unchanged too");
    std::fs::remove_dir(&tmp).unwrap();
    assert_run_unchanged(&dir, &before);
    // Then it goes through.
    rebin(&dir, &mut rec, &sources, || Ok(false), ("c0ffee".into(), false)).unwrap();
    assert_eq!(rec.binaries.len(), 2);
}

#[test]
fn acceptance_rebin_swap_moves_back_what_it_moved_on_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let (run, new, aside) = (tmp.path().join("run"), tmp.path().join("new"), tmp.path().join("aside"));
    std::fs::create_dir_all(&run).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    for name in ["a", "b"] {
        std::fs::write(run.join(name), format!("old {name}")).unwrap();
    }
    std::fs::write(new.join("a"), "new a").unwrap();
    // `b` has no new file: its move in fails after `a` moved.
    let pairs = [(new.join("a"), run.join("a")), (new.join("b"), run.join("b"))];
    let err = swap_in(&pairs, &aside).unwrap_err();
    assert!(format!("{err:#}").starts_with("the run is unchanged"), "{err:#}");
    for name in ["a", "b"] {
        assert_eq!(std::fs::read_to_string(run.join(name)).unwrap(), format!("old {name}"));
    }
    // With every new file there, both move in and the old ones wait aside; a target with none moves in alone.
    std::fs::write(new.join("a"), "new a").unwrap();
    std::fs::write(new.join("b"), "new b").unwrap();
    std::fs::write(new.join("c"), "new c").unwrap();
    let mut pairs = pairs.to_vec();
    pairs.push((new.join("c"), run.join("c")));
    let moved = swap_in(&pairs, &aside).unwrap();
    assert_eq!(moved.len(), 3);
    assert_eq!(std::fs::read_to_string(run.join("b")).unwrap(), "new b");
    assert_eq!(std::fs::read_to_string(aside.join("b")).unwrap(), "old b");
    restore(&moved).unwrap();
    assert_eq!(std::fs::read_to_string(run.join("b")).unwrap(), "old b");
    assert!(!run.join("c").exists(), "a target that had no old one is removed");
}

/// A9: `--no-quota-hold` on a resumed run sets `[quota] claude = false` in its user config, keeps the rest of it, and
/// records `quota_off`; a second call changes nothing more.
#[test]
fn acceptance_no_quota_hold_turns_the_economy_off_for_the_run() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(
        dir.join("config.toml"),
        "schema = 1

[ops]
root = \"x/ops\"

[quota]
claude = true
",
    )
    .unwrap();
    let rec = Record {
        stamp: "20260101T000000Z".into(),
        ..Record::default()
    };
    rec.save(dir).unwrap();
    super::quota_off_run(dir).unwrap();
    let config: toml::Table = toml::from_str(&std::fs::read_to_string(dir.join("config.toml")).unwrap()).unwrap();
    assert_eq!(config["quota"]["claude"].as_bool(), Some(false), "{config:?}");
    assert_eq!(config["ops"]["root"].as_str(), Some("x/ops"), "the rest stays");
    let back = Record::load(dir).unwrap();
    assert!(back.quota_off);
    super::quota_off_run(dir).unwrap();
    assert_eq!(Record::load(dir).unwrap(), back);
}
