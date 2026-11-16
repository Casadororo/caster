//! The cockpit's model, derived from one snapshot with plain rules: what the owner is asked for and what each ask
//! unblocks, the "on go" list, the questions' options and defaults (caster-formats), the planned slices, the areas
//! and the slices each ask touches. Built once per snapshot; the views only read it.
//!
//! The asks come from typed state (architecture §14, `typed`): the hold, the open questions with their defaults
//! and the slices they block, the owner gates waiting for a sign-off, the rejected slices awaiting a diagnosis
//! decision, the budget verdict and a push owed, with the `next` actions as the "on go" list. Built with feature
//! `legacy-prose`, they are read from the orchestrator's words instead (`asks`, `prose`), for a project whose
//! orchestrator predates typed state. The prose parser also compiles for the tests, so its tests run in every build.

#[cfg(any(test, feature = "legacy-prose"))]
pub mod asks;
#[cfg(any(test, feature = "legacy-prose"))]
mod prose;
#[cfg_attr(feature = "legacy-prose", allow(dead_code))]
mod typed;
pub mod work;

use crate::config::Config;
use crate::model::{Feed, Snapshot, Stage};
use caster_contracts::owner::Question as OwnerQuestion;
use caster_core::ids::IdGrammar;
use caster_formats::questions::ParsedQuestion as Parsed;
use chrono::{DateTime, Utc};
use work::{AreaRow, Ids, Planned, Tile};

/// Something said, and when: a message of the orchestrator's, the owner's, or one line of either.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub text: String,
    pub when: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    /// The work is on hold (or, in a legacy project, the orchestrator paused for the word): go resumes it.
    Go,
    /// The orchestrator's session waits but names nothing in particular.
    Reply,
    Question(u32),
    /// A push to origin is owed.
    Push,
    /// An owner gate waits for a sign-off (in a legacy project, something the job's needs name).
    SignOff,
    /// A slice was rejected and awaits the owner's decision on a diagnosis.
    Rejected,
    /// The budget says slow down or hold.
    Budget,
    /// The open questions that block nothing: each carries a default.
    Later,
}

/// One thing the owner is asked for, ranked by what it unblocks.
#[derive(Debug, Clone)]
pub struct Ask {
    pub kind: AskKind,
    /// The left column of its one-liner: "go", "Q22", "sign-off", "push", "budget", "later".
    pub key: String,
    /// What it unblocks, in a few words.
    pub line: String,
    pub since: Option<DateTime<Utc>>,
    pub rank: u32,
    /// The slices (and planned slices) it touches.
    pub links: Vec<String>,
    /// For a sign-off: what it is (the gate's name; a legacy "W2 palette").
    pub title: String,
    /// What the conversation said of it (legacy).
    pub said: Option<Said>,
    /// For `Later`: the questions in it.
    pub later: Vec<u32>,
    /// For a sign-off: the owner gate (`[[owner_gates]]`) that `signoff <gate>` names, when it is one.
    pub gate: Option<String>,
}

impl Ask {
    pub(crate) fn new(kind: AskKind, key: &str, line: String, since: Option<DateTime<Utc>>, rank: u32) -> Self {
        Self {
            kind,
            key: key.into(),
            line,
            since,
            rank,
            links: vec![],
            title: String::new(),
            said: None,
            later: vec![],
            gate: None,
        }
    }

    pub(crate) fn with_links(mut self, links: Vec<String>) -> Self {
        self.links = links;
        self
    }
}

/// One question of the file, read for the cards and the reader.
#[derive(Debug, Clone, Default)]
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
    /// The question as caster-state reads it (its default, the slices it blocks), when the state has it.
    pub typed: Option<OwnerQuestion>,
}

impl QView {
    /// The question's typed default (the option key or the text an unanswered question falls back to).
    pub fn typed_default(&self) -> Option<&str> {
        self.typed
            .as_ref()
            .and_then(|q| q.default.as_deref())
            .map(str::trim)
            .filter(|d| !d.is_empty())
    }

    pub fn has_defaults(&self) -> bool {
        self.typed_default().is_some()
            || self
                .parsed
                .items
                .iter()
                .any(|i| !i.is_answered() && i.default_word().is_some())
    }

    /// The answer that takes the defaults, as the owner sends it: `Q<n>: <answer>` (architecture §14). A typed
    /// default is the answer itself ("Q3: b"); the legacy layout's per-option defaults are spelled out.
    pub fn defaults_reply(&self) -> Option<String> {
        if let Some(d) = self.typed_default() {
            return Some(format!("Q{}: {d}", self.n));
        }
        let text = self.parsed.defaults_reply(self.n)?;
        let prefix = format!("Question {}: ", self.n);
        let rest = text.strip_prefix(&prefix).unwrap_or(&text);
        Some(format!("Q{}: {rest}", self.n))
    }
}

/// What resuming means: the owner's words (or hold) that paused it, and what was kept.
#[derive(Debug, Clone, Default)]
pub struct Go {
    pub paused: Option<Said>,
    /// The slice whose merge was left half done (legacy).
    pub half: Option<String>,
    /// Changed files in the integration worktree.
    pub dirty: u32,
}

/// The "on go" list: numbered items, and where they were read.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    /// Each item's number and text.
    pub items: Vec<(u32, String)>,
    /// The file the list is kept in ("queue_10-28.md"), if a legacy message names one.
    pub file: Option<String>,
    /// The legacy message that lists it.
    pub said: Option<Said>,
}

#[derive(Debug, Clone, Default)]
pub struct Cockpit {
    pub asks: Vec<Ask>,
    pub queue: Queue,
    pub go: Option<Go>,
    pub questions: Vec<QView>,
    pub tiles: Vec<Tile>,
    pub areas: Vec<AreaRow>,
    /// An executor's last quota as the orchestrator reported it (legacy: its reading may be missing).
    #[cfg(feature = "legacy-prose")]
    pub kimi: Option<asks::KimiSaid>,
    /// The project's ID grammar, for short IDs.
    pub grammar: IdGrammar,
}

impl Cockpit {
    /// The model of a snapshot: typed asks, or with feature `legacy-prose` the asks read from the conversation.
    pub fn build(s: &Snapshot, cfg: &Config) -> Self {
        #[cfg(feature = "legacy-prose")]
        {
            prose::build(s, cfg)
        }
        #[cfg(not(feature = "legacy-prose"))]
        {
            typed::build(s, cfg)
        }
    }

    /// The short form of an ID under the project's grammar ("G28-E6B" -> "E6B").
    pub fn short(&self, id: &str) -> String {
        work::short_of(&self.grammar, id)
    }

    /// The asks that count toward "N need you" (the questions for later wait with their defaults).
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

/// What the orchestrator said and what the owner said, from the longer window of talk (the feed only stands in
/// when there is none).
pub(crate) fn talk_of(s: &Snapshot) -> (Vec<Said>, Vec<Said>) {
    let empty = Vec::new();
    let talk = s
        .orchestrator
        .as_ref()
        .map(|o| if o.talk.is_empty() { &o.feed } else { &o.talk })
        .unwrap_or(&empty);
    let of = |k: Feed| -> Vec<Said> {
        talk.iter()
            .filter(|x| x.kind == k)
            .map(|x| Said {
                text: x.text.clone(),
                when: x.when,
            })
            .collect()
    };
    (of(Feed::Said), of(Feed::You))
}

/// The known slices (with the planned ones added) and the planned slices: those the study commits name and the
/// plan's entries that have not started.
pub(crate) fn known_and_planned(s: &Snapshot, cfg: &Config) -> (Ids, Vec<Planned>) {
    let g = &cfg.grammar;
    let mut ids = Ids::with_grammar(g, s.slices.iter().map(|x| x.id.as_str()));
    let mut planned = work::planned(g, &work::study_sources(g, &s.slices, &s.studies), &ids, &s.known_ids);
    // The plan's entries that have not started, where no study claims them.
    for (id, title) in &s.planned {
        if !ids.is_real(id) && !planned.iter().any(|p| &p.id == id) {
            planned.push(Planned {
                id: id.clone(),
                src: String::new(),
                src_text: title.clone(),
                src_sha: String::new(),
            });
        }
    }
    for p in &planned {
        ids.add_planned(&p.id);
    }
    (ids, planned)
}

/// What marks a tile beyond its slice: its place in the "on go" list, the open question it waits on, and the merge
/// left half done.
pub(crate) struct Marks<'a> {
    pub on_go: &'a dyn Fn(&str) -> Option<u32>,
    pub hold_of: &'a dyn Fn(&str) -> Option<u32>,
    pub half: Option<&'a str>,
}

/// The tiles: every recent slice, then every planned one (named by the plan, or by what the conversation calls it).
pub(crate) fn tiles(
    s: &Snapshot,
    cfg: &Config,
    ids: &Ids,
    planned: Vec<Planned>,
    said: &[Said],
    marks: &Marks,
) -> Vec<Tile> {
    let (g, areas) = (&cfg.grammar, cfg.areas.as_slice());
    let said_ix = if planned.is_empty() {
        work::SaidIndex::default()
    } else {
        work::SaidIndex::new(said, g)
    };
    // The secondary executors: the project's, and any with runs. The primary never counts.
    let executors: Vec<&str> = cfg
        .executors
        .iter()
        .map(String::as_str)
        .chain(s.status.runs.iter().map(|r| r.executor.as_str()))
        .filter(|n| !n.is_empty() && *n != caster_core::conventions::PRIMARY_EXECUTOR)
        .collect();
    let mut tiles: Vec<Tile> = s
        .slices
        .iter()
        .enumerate()
        .map(|(i, sl)| Tile {
            id: sl.id.clone(),
            short_id: work::short_of(g, &sl.id),
            area: work::area_of(g, &sl.id, areas),
            name: work::name_of(sl, &s.agents),
            stage: Some(sl.stage),
            by_executor: executors.contains(&sl.who.as_str()),
            active: sl.active.clone(),
            half: marks.half == Some(sl.id.as_str()),
            on_go: if sl.stage == Stage::Pushed {
                None
            } else {
                (marks.on_go)(&sl.id)
            },
            hold: (marks.hold_of)(&sl.id),
            slice: Some(i),
            planned: None,
            mentions: vec![],
            updated: sl.updated,
            wide: false,
            waits_on: waits_on(s, &sl.id),
        })
        .collect();
    for p in planned {
        let sh = work::short_of(g, &p.id);
        let name = match said_ix.name(&sh) {
            n if n.is_empty() && p.in_plan() => p.src_text.clone(),
            n => n,
        };
        tiles.push(Tile {
            area: work::area_of(g, &p.id, areas),
            name,
            stage: None,
            by_executor: false,
            active: None,
            half: false,
            on_go: (marks.on_go)(&p.id),
            hold: None,
            slice: None,
            mentions: said_ix.mentions(&sh),
            updated: None,
            short_id: sh,
            waits_on: waits_on(s, &p.id),
            id: p.id.clone(),
            planned: Some(p),
            wide: false,
        });
    }
    for t in tiles.iter_mut() {
        t.wide = ids.is_ambiguous(&t.short_id);
    }
    tiles
}

/// The dependencies a slice waits on, from the snapshot's `waiting` (`caster.status/1`, as `next` lists them).
pub(crate) fn waits_on(s: &Snapshot, id: &str) -> Vec<String> {
    s.status
        .waiting
        .iter()
        .find(|w| w.id == id)
        .map(|w| w.on.clone())
        .unwrap_or_default()
}

/// A push owed to origin, when the integration branch is ahead of it.
pub(crate) fn push_ask(s: &Snapshot, rank: u32) -> Option<Ask> {
    let i = s.integration.as_ref().filter(|i| i.ahead > 0)?;
    let line = format!(
        "{} commit{} to push to origin",
        i.ahead,
        if i.ahead == 1 { "" } else { "s" }
    );
    let since = i.recent.iter().take(i.ahead as usize).filter_map(|c| c.when).min();
    Some(Ask::new(AskKind::Push, "push", line, since, rank))
}

/// The open questions that wait with their defaults, as one ask.
pub(crate) fn later_ask(later: Vec<u32>) -> Option<Ask> {
    if later.is_empty() {
        return None;
    }
    let line = format!(
        "{} older question{} with defaults",
        later.len(),
        if later.len() == 1 { "" } else { "s" }
    );
    let mut a = Ask::new(AskKind::Later, "later", line, None, 90);
    a.later = later;
    Some(a)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::*;
    use chrono::TimeZone;

    fn t(h: u32, m: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2026, 11, 1, h, m, 0).unwrap())
    }

    /// The cockpit settings of the tests: the test work map and the legacy question markers.
    pub(crate) fn cfg() -> Config {
        Config {
            areas: work::tests::test_areas(),
            locale: caster_core::locale::preset("legacy"),
            ..Config::default()
        }
    }

    pub(crate) fn snapshot() -> Snapshot {
        let item = |h, m, kind, text: &str| FeedItem::new(t(h, m), kind, text);
        let slice = |id: &str, stage, lane: &str| Slice {
            id: id.into(),
            stage,
            flags: vec![],
            who: "exec".into(),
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
                slice("G21-S3E", Stage::Reviewed, "G21-S3E: Bastion guard ring"),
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
                    title: "Golpe na cara (Bastion)".into(),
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

    // The four tests below read the asks from the conversation (the legacy prose rules of feature `legacy-prose`);
    // the typed asks have their own tests in `typed`.

    #[test]
    fn asks_rank_by_what_they_unblock() {
        let c = prose::build(&snapshot(), &cfg());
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
        assert_eq!(c.asks[3].gate, None, "a sign-off the job's needs name is no owner gate");
        assert_eq!(c.asks[4].later, [9]);
        assert_eq!(c.asks[0].since, t(14, 27));
    }

    #[test]
    fn ask_to_slice_links() {
        let c = prose::build(&snapshot(), &cfg());
        assert_eq!(c.question(22).unwrap().links, ["G30-W3", "G30-W5"], "W5 is planned");
        assert_eq!(c.question(21).unwrap().links, ["G21-S3E"], "the Bastion names S3E");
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
        let c = prose::build(&s, &cfg());
        let q23 = c.asks.iter().find(|a| a.key == "Q23").expect("asked through the needs");
        assert_eq!(q23.since, t(14, 27), "since the job last changed");
        assert_eq!(c.asks.last().unwrap().later, [9], "9 is not named: still later");
    }

    #[test]
    fn a_job_that_does_not_wait_has_no_go() {
        let mut s = snapshot();
        s.orchestrator.as_mut().unwrap().job.state = "running".into();
        let c = prose::build(&s, &cfg());
        assert!(c.go.is_none());
        assert!(
            c.asks
                .iter()
                .all(|a| a.kind != AskKind::Go && a.kind != AskKind::SignOff)
        );
        let empty = prose::build(&Snapshot::default(), &Config::default());
        assert!(empty.asks.is_empty() && empty.tiles.is_empty() && empty.areas.is_empty());
        let typed = Cockpit::build(&Snapshot::default(), &Config::default());
        assert!(typed.asks.is_empty() && typed.tiles.is_empty() && typed.areas.is_empty());
    }

    #[test]
    fn cockpit_tiles_read_the_waiting_slices_of_the_snapshot() {
        let mut s = snapshot();
        let mut w = caster_contracts::state::WaitingSlice::default();
        w.id = "G21-S3E".into();
        w.on = vec!["G28-E6B".into()];
        s.status.waiting = vec![w];
        let cock = Cockpit::build(&s, &cfg());
        let t = cock.tile("G21-S3E").expect("the waiting slice's tile");
        assert_eq!(t.waits_on, ["G28-E6B"]);
        assert_eq!(t.word(), "waiting");
        assert!(cock.tile("G28-E6B").expect("its dependency").waits_on.is_empty());
    }

    #[test]
    fn cockpit_executor_tiles_are_configured_or_have_runs() {
        let on_exec = |s: &Snapshot, c: &Config| -> Vec<String> {
            let cock = Cockpit::build(s, c);
            cock.tiles
                .iter()
                .filter(|t| t.on_executor())
                .map(|t| t.id.clone())
                .collect()
        };
        let mut s = snapshot();
        let mut c = cfg();
        assert!(
            on_exec(&s, &c).is_empty(),
            "a name neither the config nor the runs know is the primary's lane"
        );
        c.executors = vec!["exec".into()];
        assert_eq!(
            on_exec(&s, &c).len(),
            5,
            "every fixture slice names the configured executor"
        );
        let mut c = cfg();
        let mut run = caster_contracts::exec::RunSummary::default();
        run.executor = "exec".into();
        s.status.runs = vec![run];
        assert_eq!(on_exec(&s, &c).len(), 5, "an executor with runs counts without config");
        c.executors = vec![caster_core::conventions::PRIMARY_EXECUTOR.into()];
        s.slices[0].who = caster_core::conventions::PRIMARY_EXECUTOR.into();
        assert!(
            !on_exec(&s, &c).contains(&"G28-E6B".to_string()),
            "the primary never counts"
        );
    }

    #[test]
    fn cockpit_defaults_reply_is_an_answer_act() {
        let mut q = QView {
            n: 21,
            parsed: caster_formats::questions::parse_item(
                "1. (recomendo) Fila\n2. Corte\n\nResposta:\n",
                &caster_core::locale::preset("legacy"),
            ),
            ..QView::default()
        };
        assert_eq!(
            q.defaults_reply().as_deref(),
            Some("Q21: I take the defaults: 1 (Fila, recommended).")
        );
        let mut typed = OwnerQuestion::default();
        typed.n = 21;
        typed.default = Some(" b ".into());
        q.typed = Some(typed);
        assert_eq!(
            q.defaults_reply().as_deref(),
            Some("Q21: b"),
            "a typed default is the answer"
        );
        assert!(q.has_defaults());
        let reply = q.defaults_reply().unwrap_or_default();
        let act = caster_core::owner::match_owner_act(&reply, &caster_core::locale::preset("en"), &Default::default())
            .expect("the hook reads it as an answer");
        assert_eq!((act.question, act.answer.as_deref()), (Some(21), Some("b")));
    }
}
