//! The cockpit's model, derived from one snapshot with plain rules over the orchestrator's words, the slice
//! subjects and the questions file: what each ask unblocks and since when, the "on go" list, the questions' options
//! and defaults, the planned slices, the areas, the slices each ask touches, and Kimi's last quota as the
//! orchestrator reported it. Built once per snapshot; the views only read it.

pub mod asks;
pub mod questions;
pub mod work;

use crate::config::Area;
use crate::model::{Feed, Snapshot, Stage};
use asks::{KimiSaid, Need, Queue};
use chrono::{DateTime, Utc};
use questions::Parsed;
use regex::Regex;
use std::sync::LazyLock;
use work::{AreaRow, Ids, Tile};

/// Something said, and when: a message of the orchestrator's, the owner's, or one line of either.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub text: String,
    pub when: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    /// Reply go: the orchestrator paused and waits for the word.
    Go,
    /// The orchestrator waits but names nothing in particular.
    Reply,
    Question(u32),
    /// A push to origin is owed.
    Push,
    /// Something to provide or sign off, named in the job's needs.
    SignOff,
    /// The older open questions: each carries a default.
    Later,
}

/// One thing the owner is asked for, ranked by what it unblocks.
#[derive(Debug, Clone)]
pub struct Ask {
    pub kind: AskKind,
    /// The left column of its one-liner: "go", "Q22", "sign-off", "your OK", "push", "later".
    pub key: String,
    /// What it unblocks, in a few words.
    pub line: String,
    pub since: Option<DateTime<Utc>>,
    pub rank: u32,
    /// The slices (and planned slices) it touches.
    pub links: Vec<String>,
    /// For a sign-off: what it is ("W2 palette").
    pub title: String,
    /// What the conversation said of it.
    pub said: Option<Said>,
    /// For `Later`: the questions in it.
    pub later: Vec<u32>,
}

/// One question of the file, read for the cards and the reader.
#[derive(Debug, Clone)]
pub struct QView {
    pub n: u32,
    /// The title without its date.
    pub title: String,
    pub date: Option<String>,
    pub open: bool,
    pub body: String,
    pub parsed: Parsed,
    pub asked: Option<DateTime<Utc>>,
    pub mention: Option<Said>,
    pub hold: Option<Said>,
    pub why: String,
    pub links: Vec<String>,
}

impl QView {
    pub fn has_defaults(&self) -> bool {
        self.parsed
            .items
            .iter()
            .any(|i| !i.is_answered() && i.default_word().is_some())
    }
}

/// What resuming means: the owner's words that paused it, and what was kept.
#[derive(Debug, Clone, Default)]
pub struct Go {
    pub paused: Option<Said>,
    /// The slice whose merge was left half done.
    pub half: Option<String>,
    /// Changed files in the integration worktree.
    pub dirty: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Cockpit {
    pub asks: Vec<Ask>,
    pub queue: Queue,
    pub go: Option<Go>,
    pub questions: Vec<QView>,
    pub tiles: Vec<Tile>,
    pub areas: Vec<AreaRow>,
    pub kimi: Option<KimiSaid>,
}

static CREATURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([A-Z][a-z]+)\)").unwrap());

impl Cockpit {
    pub fn build(s: &Snapshot, areas: &[Area]) -> Self {
        let empty = Default::default();
        let orc = s.orchestrator.as_ref();
        // The asks come from the longer window of talk; the feed only stands in when there is none.
        let talk = orc.map(|o| if o.talk.is_empty() { &o.feed } else { &o.talk });
        let talk = talk.unwrap_or(&empty);
        let of = |k: Feed| -> Vec<Said> {
            talk.iter()
                .filter(|x| x.kind == k)
                .map(|x| Said {
                    text: x.text.clone(),
                    when: x.when,
                })
                .collect()
        };
        let said = of(Feed::Said);
        let yours = of(Feed::You);
        let mut ids = Ids::new(s.slices.iter().map(|x| x.id.as_str()));
        let queue = asks::queue(&said);
        let planned = work::planned(&work::study_sources(&s.slices, &s.studies), &ids, &s.known_ids);
        for p in &planned {
            ids.add_planned(&p.id);
        }
        let on_go = |id: &str| {
            queue
                .items
                .iter()
                .find(|(_, t)| ids.refs(t, true).iter().any(|x| x == id))
                .map(|(n, _)| *n)
        };

        // questions
        let open: Vec<u32> = s
            .questions
            .iter()
            .filter(|q| q.open > 0)
            .filter_map(|q| q.number.parse().ok())
            .collect();
        let talk = asks::question_talk(&said, &open);
        let mut qs: Vec<QView> = s
            .questions
            .iter()
            .map(|q| {
                let n: u32 = q.number.parse().unwrap_or(0);
                let (title, date) = questions::split_title(&q.title);
                let mention = talk.mention.get(&n).cloned();
                let hold = talk.hold.get(&n).cloned();
                let text = |x: &Option<Said>| x.as_ref().map(|s| s.text.clone()).unwrap_or_default();
                let links = ids.refs(&format!("{}\n{}\n{}", q.title, text(&mention), text(&hold)), true);
                QView {
                    n,
                    title,
                    date,
                    open: q.open > 0,
                    body: q.body.clone(),
                    parsed: questions::parse(&q.body),
                    asked: talk.asked.get(&n).copied(),
                    why: asks::why_of(hold.as_ref(), mention.as_ref()),
                    mention,
                    hold,
                    links,
                }
            })
            .collect();
        // A question the job's needs name is asked even when the talk window no longer mentions it.
        if let Some(o) = orc.filter(|o| o.job.needs_input()) {
            for n in asks::split_needs(&o.job.needs) {
                if let Need::Questions(nums) = n {
                    for q in qs
                        .iter_mut()
                        .filter(|q| q.open && q.asked.is_none() && nums.contains(&q.n))
                    {
                        q.asked = o.job.updated.or(s.taken);
                    }
                }
            }
        }

        // tiles
        let recap = orc.map(|o| o.recap.as_str()).unwrap_or("");
        let half = asks::half_merge(recap, &said).and_then(|h| ids.refs(&h, false).into_iter().next());
        // The slices each open question's hold line names, found once.
        let holds: Vec<(u32, Vec<String>)> = qs
            .iter()
            .filter(|q| q.open)
            .filter_map(|q| Some((q.n, ids.refs(&q.hold.as_ref()?.text, false))))
            .collect();
        let hold_of = |id: &str| holds.iter().find(|(_, r)| r.iter().any(|x| x == id)).map(|(n, _)| *n);
        let said_ix = if planned.is_empty() {
            work::SaidIndex::default()
        } else {
            work::SaidIndex::new(&said)
        };
        let mut tiles: Vec<Tile> = s
            .slices
            .iter()
            .enumerate()
            .map(|(i, sl)| Tile {
                id: sl.id.clone(),
                area: work::area_of(&sl.id, areas),
                name: work::name_of(sl, &s.agents),
                stage: Some(sl.stage),
                who: sl.who.clone(),
                active: sl.active.clone(),
                half: half.as_deref() == Some(sl.id.as_str()),
                on_go: if sl.stage == Stage::Pushed { None } else { on_go(&sl.id) },
                hold: hold_of(&sl.id),
                slice: Some(i),
                planned: None,
                mentions: vec![],
                updated: sl.updated,
                wide: false,
            })
            .collect();
        for p in planned {
            let sh = work::short(&p.id);
            tiles.push(Tile {
                area: work::area_of(&p.id, areas),
                name: said_ix.name(sh),
                stage: None,
                who: String::new(),
                active: None,
                half: false,
                on_go: on_go(&p.id),
                hold: None,
                slice: None,
                mentions: said_ix.mentions(sh),
                updated: None,
                id: p.id.clone(),
                planned: Some(p),
                wide: false,
            });
        }
        for t in tiles.iter_mut() {
            t.wide = ids.is_ambiguous(work::short(&t.id));
        }
        // A creature named in an open question's title ("(Foreman)") points at the slice that carries its name.
        for q in qs.iter_mut().filter(|q| q.open) {
            for c in CREATURE.captures_iter(&q.title) {
                for t in tiles.iter().filter(|t| !t.is_planned() && t.name.contains(&c[1])) {
                    if !q.links.contains(&t.id) {
                        q.links.push(t.id.clone());
                    }
                }
            }
        }
        let area_rows = work::area_rows(&tiles, areas);

        // asks
        let mut list: Vec<Ask> = Vec::new();
        let ask = |kind, key: &str, line: String, since, rank, links| Ask {
            kind,
            key: key.into(),
            line,
            since,
            rank,
            links,
            title: String::new(),
            said: None,
            later: vec![],
        };
        let mut go = None;
        if let Some(o) = orc.filter(|o| o.job.needs_input()) {
            let needs = asks::split_needs(&o.job.needs);
            let since = o.job.updated;
            if needs.contains(&Need::Go) || needs.is_empty() {
                let links: Vec<String> = tiles
                    .iter()
                    .filter(|t| t.on_go.is_some() && !t.pushed())
                    .map(|t| t.id.clone())
                    .collect();
                if needs.contains(&Need::Go) {
                    list.push(ask(
                        AskKind::Go,
                        "go",
                        "reply go to resume the queue".into(),
                        since,
                        0,
                        links,
                    ));
                } else {
                    let line = if o.job.detail.is_empty() {
                        "it waits for your reply".into()
                    } else {
                        o.job.detail.clone()
                    };
                    list.push(ask(AskKind::Reply, "reply", line, since, 0, vec![]));
                }
                go = Some(Go {
                    paused: asks::paused(&yours, o.job.updated),
                    half: half.clone(),
                    dirty: s.integration.as_ref().map_or(0, |i| i.dirty),
                });
            }
            for (i, n) in needs.iter().enumerate() {
                if let Need::SignOff(item) = n {
                    let (line, first) = asks::signoff_talk(item, &said, &ids);
                    let key = if line.as_ref().is_some_and(|l| l.text.contains("your OK")) {
                        "your OK"
                    } else {
                        "sign-off"
                    };
                    let mut a = ask(
                        AskKind::SignOff,
                        key,
                        format!("the {item}"),
                        first.or(line.as_ref().and_then(|l| l.when)).or(since),
                        40 + i as u32,
                        ids.refs(item, true),
                    );
                    a.title = item.clone();
                    a.said = line;
                    list.push(a);
                }
            }
        }
        for q in qs.iter().filter(|q| q.open && q.asked.is_some()) {
            let line = if !q.why.is_empty() {
                q.why.clone()
            } else {
                format!("open since {}", q.date.clone().unwrap_or_else(|| "a while".into()))
            };
            list.push(ask(
                AskKind::Question(q.n),
                &format!("Q{}", q.n),
                line,
                q.asked,
                asks::rank_of(&q.why),
                q.links.clone(),
            ));
        }
        if let Some(i) = s.integration.as_ref().filter(|i| i.ahead > 0) {
            let line = format!(
                "{} commit{} to push to origin",
                i.ahead,
                if i.ahead == 1 { "" } else { "s" }
            );
            let since = i.recent.iter().take(i.ahead as usize).filter_map(|c| c.when).min();
            list.push(ask(AskKind::Push, "push", line, since, 38, vec![]));
        }
        list.sort_by_key(|a| a.rank);
        let later: Vec<u32> = qs.iter().filter(|q| q.open && q.asked.is_none()).map(|q| q.n).collect();
        if !later.is_empty() {
            let mut a = ask(
                AskKind::Later,
                "later",
                format!(
                    "{} older question{} with defaults",
                    later.len(),
                    if later.len() == 1 { "" } else { "s" }
                ),
                None,
                90,
                vec![],
            );
            a.later = later;
            list.push(a);
        }
        Self {
            asks: list,
            queue,
            go,
            questions: qs,
            tiles,
            areas: area_rows,
            kimi: asks::kimi_said(&said),
        }
    }

    /// The asks that count toward "N need you" (the older questions wait with their defaults).
    pub fn need_count(&self) -> usize {
        self.asks.iter().filter(|a| a.kind != AskKind::Later).count()
    }

    pub fn question(&self, n: u32) -> Option<&QView> {
        self.questions.iter().find(|q| q.n == n)
    }

    pub fn tile(&self, id: &str) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.id == id)
    }

    /// The asks (other than go) that touch a slice.
    pub fn asks_of(&self, id: &str) -> impl Iterator<Item = &Ask> {
        self.asks
            .iter()
            .filter(move |a| a.kind != AskKind::Go && a.links.iter().any(|l| l == id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use chrono::TimeZone;

    fn t(h: u32, m: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2026, 11, 1, h, m, 0).unwrap())
    }

    fn snapshot() -> Snapshot {
        let item = |h, m, kind, text: &str| FeedItem {
            when: t(h, m),
            kind,
            text: text.into(),
        };
        let slice = |id: &str, stage, lane: &str| Slice {
            id: id.into(),
            stage,
            who: "kimi".into(),
            brief: None,
            lane: (!lane.is_empty()).then(|| Step {
                sha: "abc1234".into(),
                subject: lane.into(),
                when: t(1, 0),
            }),
            review: None,
            merge: None,
            active: None,
            updated: t(1, 0),
        };
        Snapshot {
            orchestrator: Some(Orchestrator {
                job: Job {
                    state: "blocked".into(),
                    needs: "reply go to resume; answer questions 21, 22; provide W2 palette".into(),
                    updated: t(14, 27),
                    ..Job::default()
                },
                feed: vec![
                    item(10, 0, Feed::Said, "S3E stays on hold until you answer question 21."),
                    item(
                        10,
                        1,
                        Feed::Said,
                        "Your palette sign-off for W2 is still open, as before.",
                    ),
                    item(
                        11,
                        0,
                        Feed::Said,
                        "Added question 22.\n- 22: your OK on the plan. The W5 lane waits for this.",
                    ),
                    item(14, 26, Feed::You, "hoje não"),
                    item(
                        14,
                        27,
                        Feed::Said,
                        "The queue for when you say go is in queue.md:\n1. finish the E6B merge;\n2. write the W5 brief.",
                    ),
                ],
                recap: "paused, with the E6B merge left half-done".into(),
                ..Orchestrator::default()
            }),
            integration: Some(Integration {
                branch: "f".into(),
                head: "h".into(),
                subject: String::new(),
                ahead: 0,
                behind: 0,
                dirty: 12,
                recent: vec![],
            }),
            slices: vec![
                slice("G28-E6B", Stage::Reviewed, "G28-E6B: Bulkhead shield"),
                slice("G21-S3E", Stage::Reviewed, "G21-S3E: Foreman neck capsule"),
                slice("G30-W2", Stage::Pushed, ""),
                slice("G30-W1", Stage::Pushed, "G30-W1: maps study, option B slices W3-W5"),
                slice("G30-W3", Stage::Pushed, ""),
            ],
            questions: vec![
                Question {
                    number: "22".into(),
                    title: "Planta (W3) — OK antes do W5 — 10-31".into(),
                    open: 1,
                    total: 1,
                    body: "1. Sim? (padrão: sim)  Resposta:\n".into(),
                },
                Question {
                    number: "21".into(),
                    title: "Golpe na cara (Foreman)".into(),
                    open: 1,
                    total: 1,
                    body: "1. (recomendo) A\n2. B\n\nResposta:\n".into(),
                },
                Question {
                    number: "9".into(),
                    title: "Munição".into(),
                    open: 1,
                    total: 1,
                    body: "Resposta:\n".into(),
                },
            ],
            ..Snapshot::default()
        }
    }

    #[test]
    fn asks_rank_by_what_they_unblock() {
        let c = Cockpit::build(&snapshot(), &crate::config::Config::default().areas);
        let keys: Vec<(&str, &str)> = c.asks.iter().map(|a| (a.key.as_str(), a.line.as_str())).collect();
        assert_eq!(
            keys,
            [
                ("go", "reply go to resume the queue"),
                ("Q22", "the W5 lane waits"),
                ("Q21", "S3E is on hold"),
                ("sign-off", "the W2 palette"),
                ("later", "1 older question with defaults"),
            ]
        );
        assert_eq!(c.need_count(), 4);
        let go = c.go.as_ref().unwrap();
        assert_eq!(go.paused.as_ref().unwrap().text, "hoje não");
        assert_eq!(go.half.as_deref(), Some("G28-E6B"));
        assert_eq!(go.dirty, 12);
        assert_eq!(c.asks[3].links, ["G30-W2"]);
        assert_eq!(c.asks[4].later, [9]);
        assert_eq!(c.asks[0].since, t(14, 27));
    }

    #[test]
    fn ask_to_slice_links() {
        let c = Cockpit::build(&snapshot(), &crate::config::Config::default().areas);
        assert_eq!(c.question(22).unwrap().links, ["G30-W3", "G30-W5"], "W5 is planned");
        assert_eq!(c.question(21).unwrap().links, ["G21-S3E"], "the Foreman names S3E");
        assert_eq!(
            c.asks[0].links,
            ["G28-E6B", "G30-W5"],
            "go touches what the queue names"
        );
        let e6b = c.tile("G28-E6B").unwrap();
        assert!(e6b.half);
        assert_eq!(e6b.on_go, Some(1));
        assert_eq!(e6b.word(), "half merged");
        assert_eq!(c.tile("G21-S3E").unwrap().hold, Some(21));
        let w5 = c.tile("G30-W5").unwrap();
        assert!(w5.is_planned());
        assert_eq!(w5.on_go, Some(2));
        assert_eq!(c.tile("G30-W4").map(|t| t.is_planned()), Some(true));
        assert_eq!(c.asks_of("G30-W5").count(), 1, "Q22");
    }

    #[test]
    fn a_question_the_needs_name_is_asked_without_talk() {
        let mut s = snapshot();
        let o = s.orchestrator.as_mut().unwrap();
        o.job.needs = "reply go to resume; answer questions 21, 22, 23".into();
        s.questions.push(Question {
            number: "23".into(),
            title: "Lanterna".into(),
            open: 1,
            total: 1,
            body: "Resposta:\n".into(),
        });
        let c = Cockpit::build(&s, &crate::config::Config::default().areas);
        let q23 = c.asks.iter().find(|a| a.key == "Q23").expect("asked through the needs");
        assert_eq!(q23.since, t(14, 27), "since the job last changed");
        assert_eq!(c.asks.last().unwrap().later, [9], "9 is not named: still later");
    }

    #[test]
    fn a_job_that_does_not_wait_has_no_go() {
        let mut s = snapshot();
        s.orchestrator.as_mut().unwrap().job.state = "running".into();
        let c = Cockpit::build(&s, &crate::config::Config::default().areas);
        assert!(c.go.is_none());
        assert!(
            c.asks
                .iter()
                .all(|a| a.kind != AskKind::Go && a.kind != AskKind::SignOff)
        );
        let empty = Cockpit::build(&Snapshot::default(), &[]);
        assert!(empty.asks.is_empty() && empty.tiles.is_empty() && empty.areas.is_empty());
    }
}
