//! The work as the map shows it: every recent slice and every planned one, each named and placed in an area.
//! Planned slices come from study commits ("option B slices W3-W11", "8 slices (E1 ..."): the IDs a study names that
//! never reached a stage. Names come from the lane agent's description, the brief, or the lane or merge subject.

use super::Said;
use crate::config::Area;
use crate::model::{Agent, Slice, Stage, StudyCommit};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(G\d\d-[A-Z]\d+[A-Z]?|D\d|[A-Z]\d+[A-Z]?)\b").unwrap());
static RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"slices ([A-Z])(\d+)-[A-Z]?(\d+)").unwrap());
static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) slices \(([A-Z])1\b").unwrap());

/// "G28-E6B" -> "E6B"; "D1" stays.
pub fn short(id: &str) -> &str {
    match id.split_once('-') {
        Some((g, rest)) if g.starts_with('G') => rest,
        _ => id,
    }
}

/// The ID's group: "G28" for "G28-E6B", the leading letters ("D") for "D1".
pub fn group(id: &str) -> &str {
    match id.split_once('-') {
        Some((g, _)) => g,
        None => {
            let n = id.chars().take_while(|c| c.is_ascii_uppercase()).count();
            &id[..n]
        }
    }
}

/// Natural order: group number, letter, number, suffix (E3, E3B, E3C, E4 ... W9, W10, W11).
pub fn id_key(id: &str) -> (u32, String, u32, String) {
    let (g, rest) = match id.split_once('-') {
        Some((g, r)) => (g.trim_start_matches('G').parse().unwrap_or(99), r),
        None => (99, id),
    };
    let letters: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits: String = rest[letters.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let suffix = rest[letters.len() + digits.len()..].to_string();
    (g, letters, digits.parse().unwrap_or(0), suffix)
}

/// Which area holds this ID: the one listing its group, else the one with no groups (the rest), else the last.
pub fn area_of(id: &str, areas: &[Area]) -> usize {
    let g = group(id);
    areas
        .iter()
        .position(|a| a.groups.iter().any(|x| x == g))
        .or_else(|| areas.iter().position(|a| a.groups.is_empty()))
        .unwrap_or(areas.len().saturating_sub(1))
}

/// Short and full IDs of the known slices, and of the planned ones, to find the slices a text names. A short ID two
/// slices share ("S1" for G21-S1 and G30-S1) names neither: only the full IDs do.
#[derive(Debug, Default, Clone)]
pub struct Ids {
    real: HashMap<String, String>,
    planned: HashMap<String, String>,
    ambiguous: HashSet<String>,
    order: Vec<String>,
}

impl Ids {
    pub fn new<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut s = Self::default();
        for id in ids {
            s.add_short(id, false);
            s.real.insert(id.to_string(), id.to_string());
            s.order.push(id.to_string());
        }
        s
    }
    pub fn add_planned(&mut self, id: &str) {
        self.add_short(id, true);
        self.planned.insert(id.to_string(), id.to_string());
    }
    fn add_short(&mut self, id: &str, planned: bool) {
        let sh = short(id);
        if sh == id || self.ambiguous.contains(sh) {
            return;
        }
        let taken = [&self.real, &self.planned]
            .into_iter()
            .any(|m| m.get(sh).is_some_and(|full| full != id));
        if taken {
            self.real.remove(sh);
            self.planned.remove(sh);
            self.ambiguous.insert(sh.to_string());
        } else if planned {
            self.planned.insert(sh.to_string(), id.to_string());
        } else {
            self.real.insert(sh.to_string(), id.to_string());
        }
    }
    /// A short ID more than one slice has.
    pub fn is_ambiguous(&self, short_id: &str) -> bool {
        self.ambiguous.contains(short_id)
    }
    pub fn is_real(&self, id: &str) -> bool {
        self.order.iter().any(|x| x == id)
    }
    /// The slices a text names ("E6B", "G30-W5"), in order, once each; planned ones too when `planned`.
    pub fn refs(&self, text: &str, planned: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in ID_RE.find_iter(text) {
            let t = m.as_str();
            let hit = self
                .real
                .get(t)
                .or_else(|| if planned { self.planned.get(t) } else { None });
            if let Some(h) = hit
                && !out.contains(h)
            {
                out.push(h.clone());
            }
        }
        out
    }
}

/// A slice the studies planned that has not started.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub id: String,
    /// The study slice that planned it, the commit subject that says so, and its sha.
    pub src: String,
    pub src_text: String,
    pub src_sha: String,
}

/// The study's slice: the ID its subject names as a lane commit, a merge, or a brief.
fn study_id(subject: &str) -> Option<String> {
    use crate::sources::pipeline::{brief_ids, lane_id, merged_id};
    lane_id(subject)
        .or_else(|| merged_id(subject))
        .or_else(|| brief_ids(subject).into_iter().next())
}

/// Planned slices from (study ID, text, sha) sources: "slices W3-W11" and "8 slices (E1 ..." name IDs in the study's
/// group; those that are neither a known slice nor `known` (reached a stage within the horizon) are planned.
pub fn planned(sources: &[(String, String, String)], ids: &Ids, known: &[String]) -> Vec<Planned> {
    let mut out: Vec<Planned> = Vec::new();
    for (src, text, sha) in sources {
        let prefix = match src.split_once('-') {
            Some((g, _)) => format!("{g}-"),
            None => String::new(),
        };
        let mut found: Vec<String> = Vec::new();
        for m in RANGE.captures_iter(text) {
            let (a, b) = (m[2].parse::<u32>().unwrap_or(0), m[3].parse::<u32>().unwrap_or(0));
            if b >= a && b - a < 40 {
                found.extend((a..=b).map(|n| format!("{prefix}{}{n}", &m[1])));
            }
        }
        for m in COUNT.captures_iter(text) {
            let n = m[1].parse::<u32>().unwrap_or(0).min(40);
            found.extend((1..=n).map(|i| format!("{prefix}{}{i}", &m[2])));
        }
        for id in found {
            if ids.is_real(&id) || known.contains(&id) || out.iter().any(|p| p.id == id) {
                continue;
            }
            let subject = text.lines().next().unwrap_or("").to_string();
            out.push(Planned {
                id,
                src: src.clone(),
                src_text: subject,
                src_sha: sha.clone(),
            });
        }
    }
    out
}

/// The study sources: the recent slices' own lane, merge and brief commits, then the study commits git found.
pub fn study_sources(slices: &[Slice], studies: &[StudyCommit]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in slices {
        for st in [&s.lane, &s.merge, &s.brief].into_iter().flatten() {
            out.push((s.id.clone(), st.subject.clone(), st.sha.clone()));
        }
    }
    for c in studies {
        if let Some(id) = study_id(&c.subject) {
            out.push((id, format!("{}\n{}", c.subject, c.body), c.sha.clone()));
        }
    }
    out
}

/// A short slice ID as a word ("W5", "E6B", "S3E"; "W5" inside "G30-W5" too).
static SHORT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{1,2}\d+[A-Z]?\b").unwrap());
/// "W5, the first dressed area."
static NAMED_THE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z]{1,2}\d+[A-Z]?), the ([a-z][a-z ]+?)[.,;]").unwrap());
/// "plan: W6 corridors and side rooms," or "and W8 decals".
static NAMED_AFTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:plan: |, and |and )([A-Z]{1,2}\d+[A-Z]?) ([a-z][a-z ]+?)(?:,|\.|;|$)").unwrap());
/// What follows the ID in a lane or merge subject: "<ID>[ merged][ (Kimi ...)]: <name>[ - ...|; ...]".
static SUBJECT_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?: merged)?(?: \(Kimi[^)]*\))?:\s*(.+?)(?: - |;|$)").unwrap());

/// What the conversation says of slices, read once: the first name it gives each short ID ("W5, the first dressed
/// area", "plan: W6 corridors and side rooms") and the lines that name each one.
#[derive(Debug, Default)]
pub struct SaidIndex {
    names: HashMap<String, String>,
    lines: HashMap<String, Vec<Said>>,
}

impl SaidIndex {
    pub fn new(said: &[Said]) -> Self {
        let mut ix = Self::default();
        for x in said {
            for ln in x.text.lines() {
                for re in [&*NAMED_THE, &*NAMED_AFTER] {
                    for m in re.captures_iter(ln) {
                        ix.names
                            .entry(m[1].to_string())
                            .or_insert_with(|| m[2].trim().to_string());
                    }
                }
                let clean = ln.trim().trim_start_matches("- ").trim();
                for w in SHORT_WORD.find_iter(ln) {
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
        if a.description.to_lowercase().starts_with("lane")
            && crate::sources::pipeline::mentions(&a.description, id)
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
    pub area: usize,
    pub name: String,
    /// None: planned.
    pub stage: Option<Stage>,
    /// "claude", "kimi" or "".
    pub who: String,
    /// What works on it now ("lane", "merge", "kimi"), if anything.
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
}

impl Tile {
    /// The ID as tiles show it: short ("E6B"), or full where the short one is shared.
    pub fn short(&self) -> &str {
        if self.wide { &self.id } else { short(&self.id) }
    }
    pub fn is_planned(&self) -> bool {
        self.stage.is_none()
    }
    pub fn pushed(&self) -> bool {
        self.stage == Some(Stage::Pushed)
    }
    /// The word a tile shows under it: planned, half merged, on hold, building, or its stage.
    pub fn word(&self) -> &'static str {
        match self.stage {
            None => "planned",
            Some(st) => {
                if let Some(a) = &self.active {
                    return if a == "merge" { "merging" } else { "building" };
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

/// The areas in config order, each with its tiles sorted naturally.
pub fn area_rows(tiles: &[Tile], areas: &[Area]) -> Vec<AreaRow> {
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
    for r in &mut rows {
        r.tiles.sort_by_key(|&i| id_key(&tiles[i].id));
    }
    rows.retain(|r| !r.tiles.is_empty());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Step;

    fn slice(id: &str, stage: Stage, lane: Option<&str>) -> Slice {
        Slice {
            id: id.into(),
            stage,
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
    fn short_group_and_natural_order() {
        assert_eq!(short("G28-E6B"), "E6B");
        assert_eq!(short("D1"), "D1");
        assert_eq!(group("G28-E6B"), "G28");
        assert_eq!(group("D1"), "D");
        let mut v = vec!["G30-W10", "G30-W9", "G28-E3C", "G28-E3", "G28-E4", "G28-E3B"];
        v.sort_by_key(|i| id_key(i));
        assert_eq!(v, ["G28-E3", "G28-E3B", "G28-E3C", "G28-E4", "G30-W9", "G30-W10"]);
    }

    #[test]
    fn areas_by_group_with_a_catch_all() {
        let areas = crate::config::Config::default().areas;
        assert_eq!(areas[area_of("G28-E1", &areas)].name, "enemies");
        assert_eq!(areas[area_of("G30-W5", &areas)].name, "maps and kits");
        assert_eq!(areas[area_of("D1", &areas)].name, "delivery");
        assert_eq!(areas[area_of("G24-A1", &areas)].name, "systems");
    }

    #[test]
    fn refs_find_short_and_full_ids() {
        let mut ids = Ids::new(["G28-E6B", "G21-S2", "D1", "G30-W3"]);
        assert_eq!(
            ids.refs("finish the E6B, E3C and K2 merges; then S2", false),
            ["G28-E6B", "G21-S2"]
        );
        assert_eq!(ids.refs("D1 and G30-W3 (W3, Sump) before W5", false), ["D1", "G30-W3"]);
        ids.add_planned("G30-W5");
        assert_eq!(ids.refs("antes do W5", true), ["G30-W5"]);
        assert!(ids.refs("antes do W5", false).is_empty());
        assert!(ids.refs("Q21 and 4bac125b", true).is_empty());
    }

    #[test]
    fn a_shared_short_id_names_neither_slice() {
        let mut ids = Ids::new(["G21-S1", "G30-S1", "G28-E6B"]);
        assert!(ids.is_ambiguous("S1"));
        assert_eq!(ids.refs("merge S1 and E6B", false), ["G28-E6B"], "S1 could be either");
        assert_eq!(ids.refs("G30-S1 then G21-S1", false), ["G30-S1", "G21-S1"]);
        ids.add_planned("G29-E6B");
        assert!(ids.is_ambiguous("E6B"), "a planned slice shares it too");
        assert!(ids.refs("E6B", true).is_empty());
        assert_eq!(ids.refs("G28-E6B", true), ["G28-E6B"]);
    }

    #[test]
    fn planned_slices_from_studies() {
        let slices = vec![
            slice(
                "G30-W1",
                Stage::Pushed,
                Some("G30-W1: Darktide maps study (darktide_maps.md), option B slices W3-W11"),
            ),
            slice("G30-W3", Stage::Pushed, None),
            slice("G30-W4", Stage::Pushed, None),
        ];
        let studies = vec![StudyCommit {
            sha: "99e531c".into(),
            when: None,
            subject: "G28-E0 merged: the Darktide enemies study - 8 slices (E1 attack kinds first), 6 owner questions"
                .into(),
            body: "docs/design/darktide_enemies.md: slices E1-E8 and owner questions".into(),
        }];
        let ids = Ids::new(slices.iter().map(|s| s.id.as_str()));
        let known: Vec<String> = ["G28-E1", "G28-E2", "G28-E3", "G28-E6", "G28-E7"]
            .map(String::from)
            .to_vec();
        let p = planned(&study_sources(&slices, &studies), &ids, &known);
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
        let ix = SaidIndex::new(&said);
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
        let mut s = slice("G28-E3C", Stage::Reviewed, Some("G28-E3C: flurry rules"));
        let lane = Agent {
            id: "a".into(),
            job: "j".into(),
            description: "Lane G28-E3C opened flurry bypasses the reaction lock (resumed)".into(),
            model: String::new(),
            status: crate::model::AgentStatus::Done,
            cwd: String::new(),
            branch: String::new(),
            started: None,
            last: None,
            context: 0,
            turns: 0,
            activity: String::new(),
        };
        assert_eq!(
            name_of(&s, std::slice::from_ref(&lane)),
            "opened flurry bypasses the reaction lock"
        );
        assert_eq!(name_of(&s, &[]), "flurry rules");
        s.brief = Some(Step {
            sha: "b".into(),
            subject: "Agents: G28-E3C (Stoker flurry) brief".into(),
            when: None,
        });
        assert_eq!(name_of(&s, &[]), "Stoker flurry");
        let d1 = Slice {
            merge: Some(Step {
                sha: "m".into(),
                subject: "D1 merged (Kimi 7ac0beb): version 0.1.0-alpha end to end; tester README".into(),
                when: None,
            }),
            ..slice("D1", Stage::Pushed, None)
        };
        assert_eq!(name_of(&d1, &[]), "version 0.1.0-alpha end to end");
    }

    #[test]
    fn counts_and_rows() {
        let areas = crate::config::Config::default().areas;
        let t = |id: &str, stage: Option<Stage>| Tile {
            id: id.into(),
            area: area_of(id, &areas),
            name: String::new(),
            stage,
            who: String::new(),
            active: None,
            half: false,
            on_go: None,
            hold: None,
            slice: None,
            planned: None,
            mentions: vec![],
            updated: None,
            wide: false,
        };
        let tiles = vec![
            t("G28-E4", None),
            t("G28-E3C", Some(Stage::Reviewed)),
            t("G28-E3", Some(Stage::Pushed)),
            t("D1", Some(Stage::Pushed)),
        ];
        let rows = area_rows(&tiles, &areas);
        assert_eq!(rows.len(), 2, "empty areas drop out");
        assert_eq!(rows[0].name, "enemies");
        let ids: Vec<&str> = rows[0].tiles.iter().map(|&i| tiles[i].id.as_str()).collect();
        assert_eq!(ids, ["G28-E3", "G28-E3C", "G28-E4"]);
        assert_eq!(counts(rows[0].tiles.iter().map(|&i| &tiles[i])), (1, 1, 1));
        assert_eq!(tiles[0].word(), "planned");
        assert_eq!(tiles[1].word(), "reviewed");
    }
}
