//! The work as the map shows it: every recent slice and every planned one, each named and placed in an area.
//! Planned slices are the plan's entries that have not started, and the IDs a study commit names ("option B slices
//! W3-W11", "8 slices (E1 ..."; caster-state's legacy study reader) that never reached a stage. Names come from
//! the lane agent's description, the brief, or the lane or merge subject. IDs follow the project's grammar
//! (caster-core); a short ID two slices share names neither.

use super::Said;
use crate::model::{Agent, Slice, Stage, StudyCommit};
use caster_contracts::config::Area;
use caster_core::ids::IdGrammar;
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// What follows the ID in a lane or merge subject: "<ID>[ merged][ (<executor> ...)]: <name>[ - ...|; ...]".
static SUBJECT_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?: merged)?(?: \([^)]*\))?:\s*(.+?)(?: - |;|$)").expect("subject tail compiles"));

/// The short form of an ID under a grammar: its step, or the whole ID ("G28-E6B" -> "E6B"; "D1" stays).
pub fn short_of(g: &IdGrammar, id: &str) -> String {
    match g.parse(id) {
        Some(x) => caster_core::ids::short(&x).to_string(),
        None => id.to_string(),
    }
}

/// The keys an area's groups match: the track of a stepped ID ("G28" for "G28-E6B"); for an ID that is only a
/// track, the track and its leading letters ("D1" and "D").
fn group_keys(g: &IdGrammar, id: &str) -> Vec<String> {
    match g.parse(id) {
        Some(x) if x.step.is_some() => vec![x.track],
        Some(x) => {
            let letters: String = x.track.chars().take_while(|c| c.is_alphabetic()).collect();
            vec![x.track, letters]
        }
        None => vec![id.to_string()],
    }
}

/// Which area holds this ID: the one listing its group, else the one with no groups (the rest), else the last.
pub fn area_of(g: &IdGrammar, id: &str, areas: &[Area]) -> usize {
    let keys = group_keys(g, id);
    areas
        .iter()
        .position(|a| a.groups.iter().any(|x| keys.iter().any(|k| k == x)))
        .or_else(|| areas.iter().position(|a| a.groups.is_empty()))
        .unwrap_or(areas.len().saturating_sub(1))
}

/// The known slices and the planned ones, to find the slices a text names. A short ID two slices share ("S1" for
/// G21-S1 and G30-S1), planned or not, names neither: only the full IDs do.
#[derive(Debug, Default, Clone)]
pub struct Ids {
    g: IdGrammar,
    all: caster_core::ids::Ids,
    real: Vec<String>,
}

impl Ids {
    /// The known slices under the default grammar.
    #[cfg(test)]
    pub fn new<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        Self::with_grammar(&IdGrammar::default(), ids)
    }

    /// The known slices under the project's grammar; strings the grammar rejects are ignored.
    pub fn with_grammar<'a>(g: &IdGrammar, ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut s = Self {
            g: g.clone(),
            ..Self::default()
        };
        for id in ids {
            if let Some(x) = g.parse(id) {
                s.all.insert(x);
                s.real.push(id.to_string());
            }
        }
        s
    }

    pub fn add_planned(&mut self, id: &str) {
        if let Some(x) = self.g.parse(id) {
            self.all.insert(x);
        }
    }

    /// A short ID more than one slice has.
    pub fn is_ambiguous(&self, short_id: &str) -> bool {
        self.all.is_ambiguous(short_id)
    }

    pub fn is_real(&self, id: &str) -> bool {
        self.real.iter().any(|x| x == id)
    }

    /// The slices a text names ("E6B", "G30-W5"), in order, once each; planned ones too when `planned`.
    pub fn refs(&self, text: &str, planned: bool) -> Vec<String> {
        self.all
            .find_known(&self.g, text)
            .into_iter()
            .map(|x| x.raw)
            .filter(|id| planned || self.is_real(id))
            .collect()
    }
}

/// A slice planned that has not started.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub id: String,
    /// The study slice that planned it, the commit subject that says so, and its sha; for a plan entry, an empty
    /// `src` and the entry's title.
    pub src: String,
    pub src_text: String,
    pub src_sha: String,
}

impl Planned {
    /// Planned by the plan file rather than by a study.
    pub fn in_plan(&self) -> bool {
        self.src.is_empty()
    }
}

/// Planned slices from (study ID, text, sha) sources: "slices W3-W11" and "8 slices (E1 ..." name IDs in the study's
/// track; those that are neither a known slice nor `known` (reached a stage) are planned.
pub fn planned(g: &IdGrammar, sources: &[(String, String, String)], ids: &Ids, known: &[String]) -> Vec<Planned> {
    let mut out: Vec<Planned> = Vec::new();
    for (src, text, sha) in sources {
        for id in caster_state::studies::planned_ids(g.parse(src).as_ref(), text, g) {
            if ids.is_real(&id) || known.contains(&id) || out.iter().any(|p| p.id == id) {
                continue;
            }
            out.push(Planned {
                id,
                src: src.clone(),
                src_text: text.lines().next().unwrap_or("").to_string(),
                src_sha: sha.clone(),
            });
        }
    }
    out
}

/// The study sources: the recent slices' own lane, merge and brief commits, then the study commits git found (the
/// study slice being the first ID its subject names).
pub fn study_sources(g: &IdGrammar, slices: &[Slice], studies: &[StudyCommit]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in slices {
        for st in [&s.lane, &s.merge, &s.brief].into_iter().flatten() {
            out.push((s.id.clone(), st.subject.clone(), st.sha.clone()));
        }
    }
    for c in studies {
        if let Some(id) = g.find_all(&c.subject).into_iter().find(|t| g.is_id(t)) {
            out.push((id.to_string(), format!("{}\n{}", c.subject, c.body), c.sha.clone()));
        }
    }
    out
}

/// What the conversation says of slices, read once: the first name it gives each short ID ("W5, the first dressed
/// area", "plan: W6 corridors and side rooms") and the lines that name each one.
#[derive(Debug, Default)]
pub struct SaidIndex {
    names: HashMap<String, String>,
    lines: HashMap<String, Vec<Said>>,
}

impl SaidIndex {
    /// The index of `said` under the grammar's step pattern; a short ID carries a digit.
    pub fn new(said: &[Said], g: &IdGrammar) -> Self {
        let step = g.step_regex();
        let word = Regex::new(&format!(r"\b(?:{step})\b")).ok();
        let named = [
            // "W5, the first dressed area."
            Regex::new(&format!(r"\b({step}), the ([a-z][a-z ]+?)[.,;]")).ok(),
            // "plan: W6 corridors and side rooms," or "and W8 decals".
            Regex::new(&format!(r"(?:plan: |, and |and )({step}) ([a-z][a-z ]+?)(?:,|\.|;|$)")).ok(),
        ];
        let short = |s: &str| s.chars().any(|c| c.is_ascii_digit());
        let mut ix = Self::default();
        for x in said {
            for ln in x.text.lines() {
                for re in named.iter().flatten() {
                    for m in re.captures_iter(ln) {
                        if short(&m[1]) {
                            ix.names
                                .entry(m[1].to_string())
                                .or_insert_with(|| m[2].trim().to_string());
                        }
                    }
                }
                let clean = ln.trim().trim_start_matches("- ").trim();
                for w in word
                    .iter()
                    .flat_map(|re| re.find_iter(ln))
                    .filter(|w| short(w.as_str()))
                {
                    let list = ix.lines.entry(w.as_str().to_string()).or_default();
                    if !list.iter().any(|m| m.text == clean) {
                        list.push(Said {
                            text: clean.to_string(),
                            when: x.when,
                        });
                    }
                }
            }
        }
        ix
    }

    /// A planned slice's name from the conversation, or "".
    pub fn name(&self, short_id: &str) -> String {
        self.names.get(short_id).cloned().unwrap_or_default()
    }

    /// The lines of the conversation that name a slice, oldest first, once each.
    pub fn mentions(&self, short_id: &str) -> Vec<Said> {
        self.lines.get(short_id).cloned().unwrap_or_default()
    }
}

/// Whether `text` names `id` as a whole word.
fn mentions(text: &str, id: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
    text.match_indices(id)
        .any(|(i, _)| !word(text[..i].chars().next_back()) && !word(text[i + id.len()..].chars().next()))
}

/// The text after the first "<id><whitespace>" in `text`, if any.
fn after_id<'a>(text: &'a str, id: &str) -> Option<&'a str> {
    text.match_indices(id).find_map(|(i, _)| {
        let rest = &text[i + id.len()..];
        let t = rest.trim_start();
        (t.len() < rest.len() && !t.is_empty()).then_some(t)
    })
}

/// A slice's name: from the lane agent's description, else the brief ("<ID> (name)"), else the lane or merge subject.
pub fn name_of(s: &Slice, agents: &[Agent]) -> String {
    let id = s.id.as_str();
    for a in agents {
        if a.role() == "lane"
            && mentions(&a.description, id)
            && let Some(t) = after_id(&a.description, id)
        {
            let t = match t.strip_suffix("(resumed)") {
                Some(r) if r.ends_with(char::is_whitespace) && !r.trim().is_empty() => r.trim_end(),
                _ => t,
            };
            return t.to_string();
        }
    }
    if let Some(b) = &s.brief {
        let name = b.subject.match_indices(id).find_map(|(i, _)| {
            let r = b.subject[i + id.len()..].strip_prefix(" (")?;
            let end = r.find(')')?;
            (end > 0).then(|| r[..end].to_string())
        });
        if let Some(n) = name {
            return n;
        }
    }
    // "<ID>: name", "STATUS: <ID>: name", "... and <ID> merged: name".
    for st in [&s.lane, &s.merge].into_iter().flatten() {
        let subj = st.subject.as_str();
        for (i, _) in subj.match_indices(id) {
            let before = &subj[..i];
            if (before.is_empty() || before == "STATUS: " || before.ends_with("and "))
                && let Some(m) = SUBJECT_TAIL.captures(&subj[i + id.len()..])
            {
                return m[1].to_string();
            }
        }
    }
    String::new()
}

/// One tile of the map: a slice that exists (with its stage) or a planned one.
#[derive(Debug, Clone)]
pub struct Tile {
    pub id: String,
    /// Its short ID under the project's grammar.
    pub short_id: String,
    pub area: usize,
    pub name: String,
    /// None: planned.
    pub stage: Option<Stage>,
    /// Its builder (the slice's `who`) is a secondary executor: one the project configures (`[executors.<name>]`)
    /// or one with runs. The primary (`claude`), and a name that neither the config nor the runs know, are not.
    pub by_executor: bool,
    /// What works on it now ("lane", "merge", an executor's name), if anything.
    pub active: Option<String>,
    /// The merge left half done in the integration worktree.
    pub half: bool,
    /// The first item of the "on go" list that names it (open or planned slices only).
    pub on_go: Option<u32>,
    /// The open question it waits on ("S3E stays on hold until you answer question 21").
    pub hold: Option<u32>,
    /// The index in the snapshot's slices, for a slice that exists.
    pub slice: Option<usize>,
    /// For a planned slice: where it was planned, and what the conversation said of it.
    pub planned: Option<Planned>,
    pub mentions: Vec<Said>,
    pub updated: Option<DateTime<Utc>>,
    /// Its short ID is another tile's too ("S1" of G21-S1 and G30-S1): it is shown in full.
    pub wide: bool,
    /// The dependencies it waits on that have not merged (the snapshot's `waiting`, as `next` lists them).
    pub waits_on: Vec<String>,
}

impl Tile {
    /// The ID as tiles show it: short ("E6B"), or full where the short one is shared.
    pub fn short(&self) -> &str {
        if self.wide || self.short_id.is_empty() {
            &self.id
        } else {
            &self.short_id
        }
    }
    pub fn is_planned(&self) -> bool {
        self.stage.is_none()
    }
    pub fn pushed(&self) -> bool {
        self.stage == Some(Stage::Pushed)
    }
    /// Run by a secondary executor rather than the primary's agents or workflows (see [`Tile::by_executor`]).
    pub fn on_executor(&self) -> bool {
        self.by_executor
    }
    /// The word a tile shows under it: waiting (on a dependency), planned, half merged, on hold, merging,
    /// reviewing, building, or its stage.
    pub fn word(&self) -> &'static str {
        if !self.waits_on.is_empty() && self.active.is_none() && !self.half && self.hold.is_none() {
            return "waiting";
        }
        match self.stage {
            None => "planned",
            Some(st) => {
                if let Some(a) = &self.active {
                    return match a.as_str() {
                        "merge" => "merging",
                        "review" => "reviewing",
                        _ => "building",
                    };
                }
                if self.half {
                    "half merged"
                } else if self.hold.is_some() {
                    "on hold"
                } else {
                    st.label()
                }
            }
        }
    }
}

/// The tiles of one area, in natural ID order.
#[derive(Debug, Clone)]
pub struct AreaRow {
    pub name: String,
    pub tiles: Vec<usize>,
}

/// (done, in flight, planned) among some tiles.
pub fn counts<'a>(tiles: impl IntoIterator<Item = &'a Tile>) -> (usize, usize, usize) {
    let mut c = (0, 0, 0);
    for t in tiles {
        match t.stage {
            None => c.2 += 1,
            Some(Stage::Pushed) => c.0 += 1,
            Some(_) => c.1 += 1,
        }
    }
    c
}

/// The areas in config order, each with its tiles sorted naturally under the grammar.
pub fn area_rows(g: &IdGrammar, tiles: &[Tile], areas: &[Area]) -> Vec<AreaRow> {
    let mut rows: Vec<AreaRow> = areas
        .iter()
        .map(|a| AreaRow {
            name: a.name.clone(),
            tiles: vec![],
        })
        .collect();
    if rows.is_empty() {
        rows.push(AreaRow {
            name: "work".into(),
            tiles: vec![],
        });
    }
    for (i, t) in tiles.iter().enumerate() {
        let a = t.area.min(rows.len() - 1);
        rows[a].tiles.push(i);
    }
    let key = |id: &str| match g.parse(id) {
        Some(x) => g.sort_key(&x),
        None => (id.to_string(), 0, id.to_string()),
    };
    for r in &mut rows {
        r.tiles.sort_by_key(|&i| key(&tiles[i].id));
    }
    rows.retain(|r| !r.tiles.is_empty());
    rows
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{AgentStatus, Step};

    /// A work map for the tests: a group per area, a catch-all, and one area by leading letters.
    pub(crate) fn test_areas() -> Vec<Area> {
        let area = |name: &str, groups: &[&str]| {
            let mut a = Area::default();
            a.name = name.into();
            a.groups = groups.iter().map(|g| (*g).to_string()).collect();
            a
        };
        vec![
            area("engine", &["G28"]),
            area("tools", &["G21"]),
            area("levels and kits", &["G29", "G30"]),
            area("network", &["G20"]),
            area("systems", &[]),
            area("delivery", &["D"]),
        ]
    }

    fn slice(id: &str, stage: Stage, lane: Option<&str>) -> Slice {
        Slice {
            id: id.into(),
            stage,
            flags: vec![],
            who: String::new(),
            brief: None,
            lane: lane.map(|s| Step {
                sha: "479ba1e".into(),
                subject: s.into(),
                when: None,
            }),
            review: None,
            merge: None,
            active: None,
            updated: None,
        }
    }

    #[test]
    fn areas_by_group_with_a_catch_all() {
        let g = IdGrammar::default();
        let areas = test_areas();
        assert_eq!(areas[area_of(&g, "G28-E1", &areas)].name, "engine");
        assert_eq!(areas[area_of(&g, "G30-W5", &areas)].name, "levels and kits");
        assert_eq!(
            areas[area_of(&g, "D1", &areas)].name,
            "delivery",
            "a track-only ID by its letters"
        );
        assert_eq!(areas[area_of(&g, "G24-A1", &areas)].name, "systems");
        assert_eq!(area_of(&g, "G24-A1", &[]), 0, "no areas: everything in the one row");
    }

    #[test]
    fn planned_slices_from_studies() {
        let g = IdGrammar::default();
        let slices = vec![
            slice(
                "G30-W1",
                Stage::Pushed,
                Some("G30-W1: levels study (levels.md), option B slices W3-W11"),
            ),
            slice("G30-W3", Stage::Pushed, None),
            slice("G30-W4", Stage::Pushed, None),
        ];
        let mut study = StudyCommit::default();
        study.sha = "99e531c".into();
        study.subject = "G28-E0 merged: the engine study - 8 slices (E1 input kinds first), 6 owner questions".into();
        study.body = "docs/design/engine.md: slices E1-E8 and owner questions".into();
        let ids = Ids::new(slices.iter().map(|s| s.id.as_str()));
        let known: Vec<String> = ["G28-E1", "G28-E2", "G28-E3", "G28-E6", "G28-E7"]
            .map(String::from)
            .to_vec();
        let p = planned(&g, &study_sources(&g, &slices, &[study]), &ids, &known);
        let got: Vec<&str> = p.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            got,
            [
                "G30-W5", "G30-W6", "G30-W7", "G30-W8", "G30-W9", "G30-W10", "G30-W11", "G28-E4", "G28-E5", "G28-E8"
            ]
        );
        assert_eq!(p[0].src, "G30-W1");
        assert_eq!(p[0].src_sha, "479ba1e");
        assert_eq!(p[7].src, "G28-E0");
        assert!(!p[7].in_plan());
        assert!(
            p[7].src_text.starts_with("G28-E0 merged"),
            "the subject only: {}",
            p[7].src_text
        );
    }

    #[test]
    fn planned_names_from_the_conversation() {
        let said = vec![
            Said {
                text: "Next on the critical path: W5, the first dressed area. It needs W3's fixes.".into(),
                when: None,
            },
            Said {
                text: "- per the plan: W6 corridors and side rooms, and W8 decals".into(),
                when: None,
            },
        ];
        let ix = SaidIndex::new(&said, &IdGrammar::default());
        assert_eq!(ix.name("W5"), "first dressed area");
        assert_eq!(ix.name("W6"), "corridors and side rooms");
        assert_eq!(ix.name("W8"), "decals");
        assert_eq!(ix.name("W9"), "");
        assert_eq!(ix.mentions("W5").len(), 1);
        assert_eq!(ix.mentions("W3").len(), 1, "W3's counts");
        assert!(ix.mentions("W30").is_empty());
    }

    #[test]
    fn names_from_agents_briefs_and_subjects() {
        let mut s = slice("G28-E3C", Stage::Reviewed, Some("G28-E3C: retry rules"));
        let lane = Agent {
            id: "a".into(),
            job: "j".into(),
            description: "Lane G28-E3C cached retries skip the rate limiter (resumed)".into(),
            status: AgentStatus::Done,
            ..Agent::default()
        };
        assert_eq!(
            name_of(&s, std::slice::from_ref(&lane)),
            "cached retries skip the rate limiter"
        );
        assert_eq!(name_of(&s, &[]), "retry rules");
        s.brief = Some(Step {
            sha: "b".into(),
            subject: "Agents: G28-E3C (retry backoff) brief".into(),
            when: None,
        });
        assert_eq!(name_of(&s, &[]), "retry backoff");
        let d1 = Slice {
            merge: Some(Step {
                sha: "m".into(),
                subject: "D1 merged (executor 7ac0beb): version 0.1.0-alpha end to end; tester README".into(),
                when: None,
            }),
            ..slice("D1", Stage::Pushed, None)
        };
        assert_eq!(name_of(&d1, &[]), "version 0.1.0-alpha end to end");
    }

    #[test]
    fn counts_and_rows() {
        let g = IdGrammar::default();
        let areas = test_areas();
        let t = |id: &str, stage: Option<Stage>| Tile {
            id: id.into(),
            short_id: short_of(&g, id),
            area: area_of(&g, id, &areas),
            name: String::new(),
            stage,
            by_executor: false,
            active: None,
            half: false,
            on_go: None,
            hold: None,
            slice: None,
            planned: None,
            mentions: vec![],
            updated: None,
            wide: false,
            waits_on: vec![],
        };
        let tiles = vec![
            t("G28-E4", None),
            t("G28-E3C", Some(Stage::Reviewed)),
            t("G28-E3", Some(Stage::Pushed)),
            t("D1", Some(Stage::Pushed)),
        ];
        let rows = area_rows(&g, &tiles, &areas);
        assert_eq!(rows.len(), 2, "empty areas drop out");
        assert_eq!(rows[0].name, "engine");
        let ids: Vec<&str> = rows[0].tiles.iter().map(|&i| tiles[i].id.as_str()).collect();
        assert_eq!(ids, ["G28-E3", "G28-E3C", "G28-E4"]);
        assert_eq!(counts(rows[0].tiles.iter().map(|&i| &tiles[i])), (1, 1, 1));
        assert_eq!(tiles[0].word(), "planned");
        assert_eq!(tiles[1].word(), "reviewed");
        assert_eq!(tiles[1].short(), "E3C");
        assert_eq!(tiles[3].short(), "D1");
        // What works on a slice names the word: a merger merges, a reviewer reviews, anything else builds.
        for (role, word) in [
            ("merge", "merging"),
            ("review", "reviewing"),
            ("lane", "building"),
            ("codex", "building"),
        ] {
            let mut busy = tiles[1].clone();
            busy.active = Some(role.into());
            assert_eq!(busy.word(), word, "{role}");
        }
        // A slice that waits on a dependency says so, planned or briefed, until something works on it.
        let mut waits = tiles[0].clone();
        waits.waits_on = vec!["G28-E3C".into()];
        assert_eq!(waits.word(), "waiting");
        waits.active = Some("lane".into());
        assert_eq!(
            waits.word(),
            "planned",
            "a planned tile keeps its word while something works on it"
        );
    }
}
