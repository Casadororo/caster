//! The demo project the README screenshots are drawn from (`caster cockpit --demo`, `cargo xtask screenshots`):
//! a believable `acme-api` afternoon, built in memory and drawn by the real views. Nothing here reads a project,
//! a session or the network.
//!
//! Every time is relative to one instant, Tuesday 10 November 2026 at 14:32 in the machine's own time zone, so the
//! clock times the views print (always local) are the same on every machine.

use crate::config::Config;
use crate::model::*;
use caster_contracts::config::{ProjectConfig, UserConfig};
use caster_contracts::economy::Verdict;
use caster_contracts::owner::{NewQuestion, QuestionOption};
use caster_contracts::state::{ActionKind, NextAction};
use chrono::{DateTime, Duration as D, Local, TimeZone, Utc};
use std::path::PathBuf;

/// The demo's `caster.toml`: three areas, one owner gate, one executor.
const CONFIG: &str = r#"schema = 1

[project]
id = "acme-api"
name = "acme-api"
milestone = "billing v2"

[gate]
verify = "make check"

[[owner_gates]]
name = "billing-beta"
covers = ["B1-*"]

[[areas]]
name = "billing"
groups = ["B1"]

[[areas]]
name = "webhooks"
groups = ["W1"]

[[areas]]
name = "platform"
groups = ["P1"]

[executors.codex]
enabled = true
"#;

/// The instant every demo time is relative to: Tuesday 10 November 2026, 14:32 local time.
pub fn instant() -> DateTime<Utc> {
    Local.with_ymd_and_hms(2026, 11, 10, 14, 32, 0).earliest().map_or_else(
        || Utc.with_ymd_and_hms(2026, 11, 10, 14, 32, 0).unwrap(),
        |t| t.with_timezone(&Utc),
    )
}

/// The demo's cockpit settings.
pub fn config() -> Config {
    let p: ProjectConfig = toml::from_str(CONFIG).expect("the demo caster.toml parses");
    Config::build(&p, "acme-api", PathBuf::from("acme-api"), &UserConfig::default())
}

fn window(label: &str, used: f64, resets: DateTime<Utc>) -> Window {
    let mut w = Window::default();
    w.label = label.into();
    w.used = used;
    w.resets = Some(resets);
    w
}

fn question(
    title: &str,
    q: &str,
    context: &str,
    options: &[(&str, &str, bool)],
    default: Option<&str>,
    blocks: &[&str],
) -> NewQuestion {
    let mut n = NewQuestion::default();
    n.title = title.into();
    n.question = q.into();
    n.context = context.into();
    n.options = options
        .iter()
        .map(|(k, t, r)| {
            let mut o = QuestionOption::default();
            o.key = (*k).into();
            o.text = (*t).into();
            o.recommended = *r;
            o
        })
        .collect();
    n.default = default.map(String::from);
    n.blocks = blocks.iter().map(|b| (*b).to_string()).collect();
    n
}

/// The demo's questions file, as `caster ask add` writes it.
fn questions_file(cfg: &Config) -> String {
    let mut text = String::new();
    for q in [
        question(
            "Billing rounding",
            "How should prorated amounts round?",
            "Mid-cycle plan changes produce fractions of a cent.",
            &[
                ("a", "Round half to even, per line item", true),
                ("b", "Round once, on the invoice total", false),
            ],
            Some("a"),
            &[],
        ),
        question(
            "Webhook retry schedule",
            "How long should a failing webhook be retried before it goes to the dead-letter queue?",
            "Customers asked for at least a day. Each retry costs one queue message.",
            &[
                ("1", "Exponential backoff, 8 attempts over 24 h", true),
                ("2", "Every 15 minutes for 6 h, then stop", false),
                ("3", "Make it a per-endpoint setting", false),
            ],
            None,
            &["W1-DLQ"],
        ),
    ] {
        let (t, _) = caster_formats::questions::add(&text, &q, &cfg.locale);
        text = t;
    }
    text
}

/// The demo snapshot: the orchestrator waits on one answer while three lanes and an executor build.
pub fn snapshot(cfg: &Config) -> Snapshot {
    let at = instant();
    let ago = |m: i64| Some(at - D::minutes(m));
    let item = |m: i64, kind: Feed, text: &str| FeedItem::new(ago(m), kind, text);
    let agent = |id: &str, desc: &str, model: &str, started: i64, ty: &str| Agent {
        id: id.into(),
        job: "7c41e2b9".into(),
        description: desc.into(),
        agent_type: ty.into(),
        model: model.into(),
        status: AgentStatus::Running,
        branch: if ty == "caster:lane" {
            format!("worktree-agent-{id}")
        } else {
            String::new()
        },
        started: ago(started),
        last: ago(1),
        context: 182_000,
        turns: 64,
        activity: "→ Bash: make check".into(),
        ..Agent::default()
    };
    let working = vec![
        agent(
            "b1-pro",
            "Lane B1-PRO: prorate plan changes",
            "claude-opus-4-5",
            52,
            "caster:lane",
        ),
        agent(
            "w1-sig",
            "Merge W1-SIG with 2 fixes",
            "claude-sonnet-4-5",
            9,
            "caster:merger",
        ),
        agent("b1-ref", "Review B1-REF", "claude-sonnet-4-5", 4, "caster:reviewer"),
    ];
    let step = |m: i64, sha: &str, subject: &str| Step {
        sha: sha.into(),
        subject: subject.into(),
        when: ago(m),
    };
    let slice = |id: &str, stage: Stage, who: &str, brief: i64, lane: Option<(i64, &str)>, merge: Option<i64>| Slice {
        id: id.into(),
        stage,
        flags: vec![],
        who: who.into(),
        brief: Some(step(brief, "3f2a91c", &format!("Brief {id}"))),
        lane: lane.map(|(m, s)| step(m, s, &format!("{id}: lane work"))),
        review: (stage >= Stage::Reviewed).then(|| (format!("{}.json", id.to_lowercase()), ago(30))),
        merge: merge.map(|m| step(m, "a91c3f2", &format!("{id} merged"))),
        active: None,
        updated: ago(brief.min(lane.map_or(brief, |l| l.0))),
    };
    let mut slices = vec![
        slice(
            "B1-INV",
            Stage::Pushed,
            "claude",
            1500,
            Some((1440, "5d0e7a1")),
            Some(1380),
        ),
        slice(
            "B1-TAX",
            Stage::Pushed,
            "claude",
            1300,
            Some((1250, "c27b9e4")),
            Some(1200),
        ),
        slice(
            "P1-MIG",
            Stage::Pushed,
            "codex",
            1100,
            Some((1000, "9e14b6d")),
            Some(950),
        ),
        slice("P1-RL", Stage::Merged, "claude", 400, Some((260, "41fa0c8")), Some(35)),
        slice("W1-SIG", Stage::Reviewed, "claude", 300, Some((150, "e83d215")), None),
        slice("B1-REF", Stage::Built, "claude", 240, Some((20, "0b6f4d3")), None),
        slice("B1-PRO", Stage::Building, "claude", 90, None, None),
        slice("W1-RTY", Stage::Building, "codex", 80, None, None),
        slice("W1-DLQ", Stage::Briefed, "", 60, None, None),
    ];
    for (id, who) in [
        ("W1-SIG", "merge"),
        ("B1-REF", "review"),
        ("B1-PRO", "lane"),
        ("W1-RTY", "codex"),
    ] {
        if let Some(s) = slices.iter_mut().find(|s| s.id == id) {
            s.active = Some(who.into());
        }
    }

    let mut claude = Usage::default();
    claude.provider = "claude".into();
    claude.windows = vec![
        window("5h", 46.0, at + D::minutes(158)),
        window("week", 31.0, at + D::days(4) + D::hours(3)),
    ];
    claude.read_at = at - D::seconds(40);
    let mut codex = Usage::default();
    codex.provider = "codex".into();
    codex.windows = vec![
        window("5h", 22.0, at + D::minutes(201)),
        window("week", 12.0, at + D::days(5)),
    ];
    codex.read_at = at - D::seconds(40);

    let mut s = Snapshot {
        taken: Some(at),
        claude: Some(claude),
        exec: Some(codex),
        history: (0..24)
            .map(|i| {
                let mut p = QuotaPoint::default();
                p.source = "claude".into();
                p.at = at - D::minutes(10 * (24 - i));
                p.windows = vec![
                    ("5h".into(), 8.0 + 1.6 * i as f64),
                    ("week".into(), 26.0 + i as f64 / 5.0),
                ];
                p
            })
            .collect(),
        integration: Some(Integration {
            branch: "main".into(),
            head: "a91c3f2".into(),
            subject: "P1-RL merged: per-key rate limits".into(),
            ahead: 1,
            behind: 0,
            dirty: 0,
            recent: vec![Commit {
                sha: "a91c3f2".into(),
                when: ago(35),
                subject: "P1-RL merged: per-key rate limits".into(),
                pushed: false,
            }],
        }),
        orchestrator: Some(Orchestrator {
            job: Job {
                short: "7c41e2b9".into(),
                name: "acme-api".into(),
                state: "blocked".into(),
                detail: "W1-DLQ waits on the retry schedule".into(),
                needs: "answer question 2; sign off billing-beta when you are ready".into(),
                session_id: "demo".into(),
                updated: ago(6),
                tokens: 2_480_000,
                tasks: 3,
                live: true,
                busy: false,
                background: true,
                ..Job::default()
            },
            feed: vec![
                item(48, Feed::You, "go"),
                item(
                    47,
                    Feed::Said,
                    "Resuming. Next, from caster next:\n1. launch B1-PRO (brief committed, lints clean);\n2. route W1-RTY to codex (narrow, known cause).",
                ),
                item(46, Feed::Tool, "→ Agent: Lane B1-PRO"),
                item(31, Feed::Notice, "Agent \"Review W1-SIG\" finished: 2 findings"),
                item(
                    30,
                    Feed::Said,
                    "W1-SIG review is in: two findings, both real.\n1. fix: the signature check compares with ==, not in constant time;\n2. fix: the timestamp tolerance is not enforced.\nBoth decided fix; the merger takes them now.",
                ),
                item(10, Feed::Tool, "→ Agent: Merge W1-SIG"),
                item(
                    6,
                    Feed::Said,
                    "W1-DLQ is briefed but its retry limit depends on your answer to question 2. I'm not launching it until you decide.\n\nP1-RL is merged and waits for a push; billing-beta is ready for your sign-off.",
                ),
                item(5, Feed::TurnEnd, "1m"),
            ],
            recap: "Billing v2: proration and refunds in flight; webhooks need a retry policy.".into(),
            recap_at: ago(12),
            model: "claude-opus-4-5".into(),
            context: 118_000,
            last: ago(1),
            turn_since: None,
            working: working.clone(),
            ..Orchestrator::default()
        }),
        agents: working,
        runs: vec![ExecRun {
            executor: "codex".into(),
            slice: "W1-RTY".into(),
            running: true,
            last: "running make check".into(),
            ..ExecRun::default()
        }],
        slices,
        planned: vec![
            ("P1-OBS".into(), "Request tracing".into()),
            ("B1-CRD".into(), "Credit notes".into()),
            ("W1-RPL".into(), "Replay from the dashboard".into()),
        ],
        ..Snapshot::default()
    };

    let text = questions_file(cfg);
    let typed = caster_formats::questions::parse(&text, &cfg.locale);
    s.questions = typed
        .iter()
        .map(|q| {
            let body = caster_formats::questions::question_body(&text, q.n).unwrap_or_default();
            Question {
                number: q.n.to_string(),
                title: q.title.clone(),
                open: 1,
                total: 1,
                body,
            }
        })
        .collect();
    s.asked.insert(1, at - D::hours(26));
    s.asked.insert(2, at - D::minutes(6));
    s.status.questions = typed;

    let card = &mut s.status.card;
    card.project = "acme-api".into();
    card.at = at;
    card.budget.verdict = Verdict::Go;
    card.owner.gates_waiting = vec!["billing-beta".into()];
    let action = |kind: ActionKind, id: &str, why: &str| {
        let mut a = NextAction::default();
        a.kind = kind;
        a.id = Some(id.into());
        a.why = why.into();
        a
    };
    card.next = vec![
        action(ActionKind::Push, "P1-RL", "merged, gate passed"),
        action(ActionKind::Merge, "W1-SIG", "reviewed, 2/2 decided"),
        action(ActionKind::Launch, "W1-DLQ", "briefed"),
    ];
    s
}
