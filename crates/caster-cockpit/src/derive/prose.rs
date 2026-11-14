//! The asks read from the orchestrator's words (feature `legacy-prose`), for a project whose orchestrator predates
//! typed state: the job's needs, the "on go" list a message gives, what the conversation says of each open question
//! (when it named it, what it holds), the sign-offs the needs name, the merge left half done, and an executor's last
//! quota as the orchestrator reported it. The rules are the regexes of [`super::asks`].

use super::asks::{self, Need};
use super::{Ask, AskKind, Cockpit, Go, Marks, QView, Said, later_ask, push_ask};
use crate::config::Config;
use crate::model::Snapshot;
use caster_formats::questions::{parse_item, split_title};
use regex::Regex;
use std::sync::LazyLock;

/// A capitalised name in parentheses in a question's title ("(Bastion)"), which the slice that carries it answers.
static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([A-Z][a-z]+)\)").expect("named compiles"));

pub(super) fn build(s: &Snapshot, cfg: &Config) -> Cockpit {
    let (g, areas, loc) = (&cfg.grammar, cfg.areas.as_slice(), &cfg.locale);
    let orc = s.orchestrator.as_ref();
    let (said, yours) = super::talk_of(s);
    let (ids, planned) = super::known_and_planned(s, cfg);
    let queue = asks::queue(&said);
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
            let (title, date) = split_title(&q.title);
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
                parsed: parse_item(&q.body, loc),
                asked: talk.asked.get(&n).copied(),
                why: asks::why_of(hold.as_ref(), mention.as_ref()),
                mention,
                hold,
                links,
                typed: s.status.questions.iter().find(|t| t.n == n).cloned(),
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
    let marks = Marks {
        on_go: &on_go,
        hold_of: &hold_of,
        half: half.as_deref(),
    };
    let tiles = super::tiles(s, cfg, &ids, planned, &said, &marks);
    // A creature named in an open question's title ("(Bastion)") points at the slice that carries its name.
    for q in qs.iter_mut().filter(|q| q.open) {
        for c in NAMED.captures_iter(&q.title) {
            for t in tiles.iter().filter(|t| !t.is_planned() && t.name.contains(&c[1])) {
                if !q.links.contains(&t.id) {
                    q.links.push(t.id.clone());
                }
            }
        }
    }
    let area_rows = super::work::area_rows(g, &tiles, areas);

    // asks
    let mut list: Vec<Ask> = Vec::new();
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
                list.push(
                    Ask::new(AskKind::Go, "go", "reply go to resume the queue".into(), since, 0).with_links(links),
                );
            } else {
                let line = if o.job.detail.is_empty() {
                    "it waits for your reply".into()
                } else {
                    o.job.detail.clone()
                };
                list.push(Ask::new(AskKind::Reply, "reply", line, since, 0));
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
                let mut a = Ask::new(
                    AskKind::SignOff,
                    key,
                    format!("the {item}"),
                    first.or(line.as_ref().and_then(|l| l.when)).or(since),
                    40 + i as u32,
                )
                .with_links(ids.refs(item, true));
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
        list.push(
            Ask::new(
                AskKind::Question(q.n),
                &format!("Q{}", q.n),
                line,
                q.asked,
                asks::rank_of(&q.why),
            )
            .with_links(q.links.clone()),
        );
    }
    list.extend(push_ask(s, 38));
    list.sort_by_key(|a| a.rank);
    let later: Vec<u32> = qs.iter().filter(|q| q.open && q.asked.is_none()).map(|q| q.n).collect();
    list.extend(later_ask(later));
    Cockpit {
        asks: list,
        queue,
        go,
        questions: qs,
        tiles,
        areas: area_rows,
        #[cfg(feature = "legacy-prose")]
        kimi: asks::kimi_said(&said),
        grammar: g.clone(),
    }
}
