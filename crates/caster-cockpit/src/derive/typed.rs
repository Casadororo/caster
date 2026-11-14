//! The asks from typed state (architecture §14): `caster.status/1` and the ledger, never the orchestrator's words.
//!
//! The "Needs you" panel ranks, by what each unblocks:
//!
//! | Rank | Ask | From |
//! |---|---|---|
//! | 0 | go: the work is on hold | the card's hold (owner `hold` and `go` acts in the ledger) |
//! | 1 | reply: the orchestrator's session waits | the session's own state, when there is no hold |
//! | 10 | a question that blocks slices | the questions file (`Blocks:`) |
//! | 20 | the budget says hold | the card's budget verdict |
//! | 30 | a rejected slice awaits a diagnosis decision | the slice's `rejected` flag without `diagnose` |
//! | 38 | a push is owed | the integration branch ahead of the remote |
//! | 40 | an owner gate waits for a sign-off | the card's `owner.gates_waiting` |
//! | 45 | a question with no default that blocks nothing | the questions file |
//! | 60 | the budget says slow | the card's budget verdict |
//! | 90 | later: the questions that wait with their defaults | the questions file |
//!
//! The "on go" list is the card's `next` actions other than the owner's, as fact sentences.

use super::{Ask, AskKind, Cockpit, Go, Marks, QView, Queue, Said, later_ask, push_ask};
use crate::config::Config;
use crate::model::Snapshot;
use caster_contracts::economy::Verdict;
use caster_contracts::locale::Locale;
use caster_contracts::owner::Question as OwnerQuestion;
use caster_contracts::state::{ActionKind, Flag};
use caster_formats::questions::{QuestionItem, parse_item, split_title};

pub(super) fn build(s: &Snapshot, cfg: &Config) -> Cockpit {
    let g = &cfg.grammar;
    let card = &s.status.card;
    let (said, _) = super::talk_of(s);
    let (ids, planned) = super::known_and_planned(s, cfg);

    // The "on go" list: what `next` does once nothing waits on the owner.
    let next: Vec<_> = card.next.iter().filter(|a| a.kind != ActionKind::AskOwner).collect();
    let queue = Queue {
        items: next
            .iter()
            .enumerate()
            .map(|(i, a)| (i as u32 + 1, caster_state::action_fact(a)))
            .collect(),
        file: None,
        said: None,
    };
    let on_go = |id: &str| {
        next.iter()
            .position(|a| a.id.as_deref() == Some(id))
            .map(|i| i as u32 + 1)
    };

    let qs = question_views(s, cfg, &ids);
    let holds: Vec<(u32, Vec<String>)> = qs
        .iter()
        .filter(|q| q.open)
        .map(|q| (q.n, blocked(q, &ids)))
        .filter(|(_, b)| !b.is_empty())
        .collect();
    let hold_of = |id: &str| holds.iter().find(|(_, b)| b.iter().any(|x| x == id)).map(|(n, _)| *n);
    let marks = Marks {
        on_go: &on_go,
        hold_of: &hold_of,
        half: None,
    };
    let tiles = super::tiles(s, cfg, &ids, planned, &said, &marks);
    let area_rows = super::work::area_rows(g, &tiles, &cfg.areas);

    let mut list: Vec<Ask> = Vec::new();
    let dirty = s.integration.as_ref().map_or(0, |i| i.dirty);
    let mut go = None;
    let waiting = s.orchestrator.as_ref().filter(|o| o.job.needs_input());
    if card.hold.active {
        let reason = card.hold.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
        let line = match reason {
            Some(r) => format!("on hold: {r}"),
            None => "on hold until you say go".into(),
        };
        let links: Vec<String> = tiles
            .iter()
            .filter(|t| t.on_go.is_some() && !t.pushed())
            .map(|t| t.id.clone())
            .collect();
        list.push(Ask::new(AskKind::Go, "go", line, card.hold.since, 0).with_links(links));
        go = Some(Go {
            paused: Some(Said {
                text: reason.unwrap_or("hold").to_string(),
                when: card.hold.since,
            }),
            half: None,
            dirty,
        });
    } else if let Some(o) = waiting {
        let line = if o.job.detail.trim().is_empty() {
            "it waits for your reply".into()
        } else {
            o.job.detail.clone()
        };
        list.push(Ask::new(AskKind::Reply, "reply", line, o.job.updated, 1));
        go = Some(Go {
            paused: None,
            half: None,
            dirty,
        });
    }

    let mut later = Vec::new();
    for q in qs.iter().filter(|q| q.open) {
        let blocks = !blocked(q, &ids).is_empty() || q.typed.as_ref().is_some_and(|t| !t.blocks.is_empty());
        let (rank, line) = if blocks {
            (10, q.why.clone())
        } else if q.has_defaults() {
            later.push(q.n);
            continue;
        } else {
            let text = q.typed.as_ref().map(|t| t.question.trim()).filter(|t| !t.is_empty());
            (
                45,
                caster_io::text::one_line(text.unwrap_or("open, with no default"), 120),
            )
        };
        list.push(
            Ask::new(AskKind::Question(q.n), &format!("Q{}", q.n), line, q.asked, rank).with_links(q.links.clone()),
        );
    }

    match card.budget.verdict {
        Verdict::Hold => list.push(Ask::new(AskKind::Budget, "budget", budget_line("hold", s), None, 20)),
        Verdict::Slow => list.push(Ask::new(AskKind::Budget, "budget", budget_line("slow", s), None, 60)),
        _ => {}
    }

    for row in s
        .status
        .slices
        .iter()
        .filter(|r| r.flags.contains(&Flag::Rejected) && !r.flags.contains(&Flag::Diagnose))
    {
        let line = format!(
            "{} was rejected: a diagnosis, or not?",
            super::work::short_of(g, &row.id)
        );
        list.push(Ask::new(AskKind::Rejected, "rejected", line, row.updated, 30).with_links(vec![row.id.clone()]));
    }

    list.extend(push_ask(s, 38));

    for (i, gate) in card.owner.gates_waiting.iter().enumerate() {
        let covers: Vec<&str> = cfg
            .owner_gates
            .iter()
            .filter(|x| x.name.trim() == gate.trim())
            .flat_map(|x| x.covers.iter().map(String::as_str))
            .collect();
        let links: Vec<String> = tiles
            .iter()
            .filter(|t| {
                g.parse(&t.id)
                    .is_some_and(|id| covers.iter().any(|c| g.glob_match(c.trim(), &id)))
            })
            .map(|t| t.id.clone())
            .collect();
        let mut a = Ask::new(
            AskKind::SignOff,
            "sign-off",
            format!("gate {gate}: its slices are merged"),
            None,
            40 + i as u32,
        )
        .with_links(links);
        a.title = gate.clone();
        a.gate = Some(gate.clone());
        list.push(a);
    }

    list.sort_by_key(|a| a.rank);
    list.extend(later_ask(later));
    Cockpit {
        asks: list,
        queue,
        go,
        questions: qs,
        tiles,
        areas: area_rows,
        #[cfg(feature = "legacy-prose")]
        kimi: None,
        grammar: g.clone(),
    }
}

/// The slices an open question blocks, as known IDs (planned ones included).
fn blocked(q: &QView, ids: &super::work::Ids) -> Vec<String> {
    match &q.typed {
        Some(t) => ids.refs(&t.blocks.join("\n"), true),
        None => Vec::new(),
    }
}

/// "hold: 92% of the 5 h window used, pace fast, resets in 40m".
fn budget_line(verdict: &str, s: &Snapshot) -> String {
    let b = &s.status.card.budget;
    let mut parts = vec![verdict.to_string()];
    if let Some(p) = b.window_used_pct {
        parts.push(format!("{p}% of the 5 h window used"));
    }
    if !b.pace.trim().is_empty() {
        parts.push(format!("pace {}", b.pace.trim()));
    }
    if let Some(m) = b.resets_in_min {
        parts.push(format!("resets in {}h {:02}m", m / 60, m % 60));
    }
    match parts.split_first() {
        Some((v, rest)) if !rest.is_empty() => format!("{v}: {}", rest.join(", ")),
        _ => verdict.to_string(),
    }
}

/// Every question the state or the file knows, by number: the typed question (its default, what it blocks) with the
/// file's raw body for the reader.
fn question_views(s: &Snapshot, cfg: &Config, ids: &super::work::Ids) -> Vec<QView> {
    let loc = &cfg.locale;
    let mut ns: Vec<u32> = s.status.questions.iter().map(|q| q.n).collect();
    ns.extend(s.questions.iter().filter_map(|q| q.number.parse::<u32>().ok()));
    ns.sort_unstable();
    ns.dedup();
    ns.into_iter()
        .map(|n| {
            let typed = s.status.questions.iter().find(|q| q.n == n);
            let raw = s.questions.iter().find(|q| q.number.parse::<u32>().ok() == Some(n));
            let full_title = typed
                .map(|q| q.title.clone())
                .filter(|t| !t.trim().is_empty())
                .or_else(|| raw.map(|r| r.title.clone()))
                .unwrap_or_default();
            let (title, date) = split_title(&full_title);
            let open = match typed {
                Some(q) => q.is_open(),
                None => raw.is_some_and(|r| r.open > 0),
            };
            let body = raw
                .map(|r| r.body.clone())
                .filter(|b| !b.trim().is_empty())
                .or_else(|| typed.map(body_of))
                .unwrap_or_default();
            let mut parsed = parse_item(&body, loc);
            if let Some(q) = typed
                && parsed.items.is_empty()
            {
                parsed.items = option_items(q, loc);
            }
            let blocks: Vec<&str> = typed
                .map(|q| q.blocks.iter().map(|b| b.trim()).filter(|b| !b.is_empty()).collect())
                .unwrap_or_default();
            let text = match typed {
                Some(q) => format!("{}\n{}\n{}\n{}", blocks.join("\n"), q.title, q.question, q.context),
                None => full_title.clone(),
            };
            QView {
                n,
                title,
                date,
                open,
                body,
                parsed,
                asked: s.asked.get(&n).copied(),
                mention: None,
                hold: None,
                why: if blocks.is_empty() {
                    String::new()
                } else {
                    format!("blocks {}", blocks.join(", "))
                },
                links: ids.refs(&text, true),
                typed: typed.cloned(),
            }
        })
        .collect()
}

/// The text of a typed question for the reader when the file's body is not at hand: its question and context.
fn body_of(q: &OwnerQuestion) -> String {
    [q.question.trim(), q.context.trim()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The options of a typed question as the card's items: its key, text, first clause, recommendation and default.
fn option_items(q: &OwnerQuestion, loc: &Locale) -> Vec<QuestionItem> {
    let default = q.default.as_deref().map(str::trim).unwrap_or("");
    q.options
        .iter()
        .map(|o| {
            let mut i = QuestionItem::default();
            i.k = o.key.trim().to_string();
            i.text = o.text.trim().to_string();
            i.short = first_clause(&i.text);
            i.rec = o.recommended;
            if !default.is_empty() && default == i.k {
                i.default = Some(loc.default.to_lowercase());
                i.is_default = true;
            }
            i
        })
        .collect()
}

/// The first clause of an option, for one-line lists.
fn first_clause(text: &str) -> String {
    let cut = text.find([';', '.', ',', '(']).unwrap_or(text.len());
    let head = text[..cut].trim();
    if head.is_empty() { text.trim() } else { head }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::derive::tests::{cfg, snapshot};
    use caster_contracts::config::OwnerGate;
    use caster_contracts::owner::QuestionOption;
    use caster_contracts::state::{NextAction, SliceRow, Stage as StateStage};
    use chrono::{TimeZone, Utc};

    fn question(n: u32, title: &str, blocks: &[&str], default: Option<&str>) -> OwnerQuestion {
        let mut q = OwnerQuestion::default();
        q.n = n;
        q.title = title.into();
        q.question = format!("{title}?");
        q.blocks = blocks.iter().map(|b| (*b).to_string()).collect();
        q.default = default.map(String::from);
        q
    }

    /// The fixture snapshot with typed state: a hold, three questions, a gate waiting, a rejected slice, the next
    /// actions, and a slow budget.
    fn typed_snapshot() -> Snapshot {
        let mut s = snapshot();
        let at = Utc.with_ymd_and_hms(2026, 11, 1, 9, 30, 0).unwrap();
        let card = &mut s.status.card;
        card.hold.active = true;
        card.hold.since = Some(at);
        card.hold.reason = Some("not today".into());
        card.owner.gates_waiting = vec!["maps-1".into()];
        card.budget.verdict = Verdict::Slow;
        card.budget.window_used_pct = Some(71);
        card.budget.pace = "fast".into();
        let mut merge = NextAction::default();
        merge.kind = ActionKind::Merge;
        merge.id = Some("G28-E6B".into());
        merge.why = "reviewed, 3/3 decided".into();
        let mut brief = NextAction::default();
        brief.kind = ActionKind::Brief;
        brief.id = Some("G30-W5".into());
        brief.why = "planned".into();
        let mut owner = NextAction::default();
        owner.kind = ActionKind::AskOwner;
        owner.why = "question 22 open".into();
        card.next = vec![owner, merge, brief];
        let mut opt_a = QuestionOption::default();
        opt_a.key = "1".into();
        opt_a.text = "A, the weak spot first".into();
        opt_a.recommended = true;
        let mut q21 = question(21, "Golpe na cara (Bastion)", &["G21-S3E"], None);
        q21.options = vec![opt_a];
        s.status.questions = vec![
            q21,
            question(22, "Planta (W3) — OK antes do W5 — 10-31", &["G30-W5"], Some("sim")),
            question(9, "Munição", &[], Some("b")),
            question(30, "Lanterna", &[], None),
        ];
        let mut rejected = SliceRow::default();
        rejected.id = "G28-E6B".into();
        rejected.stage = StateStage::Built;
        rejected.flags = vec![Flag::Rejected];
        let mut diagnosed = SliceRow::default();
        diagnosed.id = "G21-S3E".into();
        diagnosed.flags = vec![Flag::Rejected, Flag::Diagnose];
        s.status.slices = vec![rejected, diagnosed];
        s.asked.insert(21, at);
        s.integration.as_mut().unwrap().ahead = 2;
        s
    }

    fn typed_cfg() -> Config {
        let mut c = cfg();
        let mut gate = OwnerGate::default();
        gate.name = "maps-1".into();
        gate.covers = vec!["G30-*".into()];
        c.owner_gates = vec![gate];
        c
    }

    #[test]
    fn typed_asks_rank_by_what_they_unblock() {
        let c = build(&typed_snapshot(), &typed_cfg());
        let keys: Vec<(&str, &str)> = c.asks.iter().map(|a| (a.key.as_str(), a.line.as_str())).collect();
        assert_eq!(
            keys,
            [
                ("go", "on hold: not today"),
                ("Q21", "blocks G21-S3E"),
                ("Q22", "blocks G30-W5"),
                ("rejected", "E6B was rejected: a diagnosis, or not?"),
                ("push", "2 commits to push to origin"),
                ("sign-off", "gate maps-1: its slices are merged"),
                ("Q30", "Lanterna?"),
                ("budget", "slow: 71% of the 5 h window used, pace fast"),
                ("later", "1 older question with defaults"),
            ],
            "the conversation's words play no part"
        );
        assert_eq!(c.need_count(), 8);
        assert_eq!(c.asks.last().unwrap().later, [9]);
        let go = c.go.as_ref().expect("the hold is the go");
        assert_eq!(go.paused.as_ref().map(|p| p.text.as_str()), Some("not today"));
        assert_eq!(go.dirty, 12);
        assert!(go.half.is_none(), "a half merge is a legacy reading");
        assert_eq!(
            c.asks[1].since,
            Some(Utc.with_ymd_and_hms(2026, 11, 1, 9, 30, 0).unwrap())
        );
        assert_eq!(c.asks[5].gate.as_deref(), Some("maps-1"));
    }

    #[test]
    fn typed_asks_link_their_slices() {
        let c = build(&typed_snapshot(), &typed_cfg());
        assert_eq!(c.question(21).unwrap().links, ["G21-S3E"]);
        assert_eq!(
            c.question(22).unwrap().links,
            ["G30-W5", "G30-W3"],
            "what it blocks first"
        );
        assert_eq!(c.tile("G21-S3E").unwrap().hold, Some(21));
        let sign = c.asks.iter().find(|a| a.kind == AskKind::SignOff).unwrap();
        assert_eq!(
            sign.links,
            ["G30-W2", "G30-W1", "G30-W3", "G30-W4", "G30-W5"],
            "the gate's covers, planned slices too"
        );
        let rejected = c.asks.iter().find(|a| a.kind == AskKind::Rejected).unwrap();
        assert_eq!(rejected.links, ["G28-E6B"]);
        assert_eq!(c.queue.items.len(), 2, "the owner's own action is not on the go list");
        assert!(
            c.queue.items[0].1.contains("G28-E6B is ready to merge"),
            "{:?}",
            c.queue.items
        );
        assert_eq!(c.tile("G28-E6B").unwrap().on_go, Some(1));
        assert_eq!(c.tile("G30-W5").unwrap().on_go, Some(2), "planned slices too");
        assert_eq!(c.asks[0].links, ["G28-E6B", "G30-W5"], "go touches the go list");
    }

    #[test]
    fn typed_questions_carry_their_defaults() {
        let c = build(&typed_snapshot(), &typed_cfg());
        let q21 = c.question(21).unwrap();
        assert_eq!(q21.title, "Golpe na cara (Bastion)");
        assert!(q21.has_defaults(), "the legacy body's recommendation");
        let q9 = c.question(9).unwrap();
        assert_eq!(q9.defaults_reply().as_deref(), Some("Q9: b"));
        let q22 = c.question(22).unwrap();
        assert_eq!(q22.date.as_deref(), Some("10-31"));
        let mut s = typed_snapshot();
        s.questions.clear();
        let c = build(&s, &typed_cfg());
        let q21 = c.question(21).unwrap();
        assert_eq!(
            q21.body, "Golpe na cara (Bastion)?",
            "the typed question stands in for the file"
        );
        assert_eq!(q21.parsed.items.len(), 1);
        assert_eq!(q21.parsed.items[0].short, "A");
        assert_eq!(q21.parsed.items[0].default_word().as_deref(), Some("recommended"));
    }

    #[test]
    fn typed_reply_without_a_hold() {
        let mut s = typed_snapshot();
        s.status.card.hold = Default::default();
        s.orchestrator.as_mut().unwrap().job.detail = "awaiting the palette".into();
        let c = build(&s, &typed_cfg());
        assert_eq!(c.asks[0].kind, AskKind::Reply);
        assert_eq!(c.asks[0].line, "awaiting the palette");
        s.orchestrator.as_mut().unwrap().job.state = "running".into();
        let c = build(&s, &typed_cfg());
        assert!(c.go.is_none());
        assert!(c.asks.iter().all(|a| !matches!(a.kind, AskKind::Go | AskKind::Reply)));
        s.status.card.budget.verdict = Verdict::Hold;
        let c = build(&s, &typed_cfg());
        assert_eq!(c.asks[2].key, "budget", "a budget hold ranks above the rejected slice");
    }
}
