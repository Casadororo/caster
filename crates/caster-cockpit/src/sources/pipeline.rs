//! Every recent slice and the stage it reached (methodology section 2), derived without any extra bookkeeping:
//! - briefed: an integration commit "Agents: <ID> (...)";
//! - building: a running agent whose description names the ID, or a running Kimi lane;
//! - built: a lane branch tip "<ID>: ..." (Claude worktree branch or the clone's `kimi/<ID>`);
//! - reviewed: `<key>_review.md` in the ops folder (key: the part after "G<n>-", lowercase);
//! - merged: an integration commit "<ID> merged ..."; pushed: that commit is on origin.

use super::git::Ref;
use crate::model::{Agent, AgentStatus, Commit, KimiRun, Slice, Stage, Step};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;

/// "G28-E6B", "D1", "G29-K2", "W4": an optional "G<digits>-", one or two capitals, digits, an optional capital.
pub fn is_id(tok: &str) -> bool {
    let rest = match tok.strip_prefix('G') {
        Some(r) if r.contains('-') => {
            let (n, r) = r.split_once('-').unwrap();
            if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            r
        }
        _ => tok,
    };
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_uppercase() && i < 2 {
        i += 1;
    }
    if i == 0 {
        return false;
    }
    let d0 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == d0 {
        return false;
    }
    if i < b.len() && b[i].is_ascii_uppercase() {
        i += 1;
    }
    i == b.len()
}

/// The review file key: "G28-E6B" -> "e6b", "D1" -> "d1".
pub fn review_key(id: &str) -> String {
    match id.split_once('-') {
        Some((g, rest)) if g.starts_with('G') => rest.to_lowercase(),
        _ => id.to_lowercase(),
    }
}

/// IDs a brief commit announces: each ID-shaped word right before " (".
pub fn brief_ids(subject: &str) -> Vec<String> {
    let Some(body) = subject.strip_prefix("Agents:") else {
        return vec![];
    };
    let mut ids = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find(" (") {
        if let Some(tok) = rest[..i].split_whitespace().last()
            && is_id(tok)
            && !ids.iter().any(|x| x == tok)
        {
            ids.push(tok.to_string());
        }
        rest = &rest[i + 2..];
    }
    ids
}

/// "G30-W3 merged: ..." or "D1 merged (Kimi 7ac0beb): ..." -> the ID.
pub fn merged_id(subject: &str) -> Option<String> {
    // Usually the subject starts with it; a combined commit says "... and G30-W1 merged: ...".
    let mut rest = subject;
    while let Some(i) = rest.find(" merged") {
        if let Some(tok) = rest[..i].split_whitespace().last()
            && is_id(tok)
        {
            return Some(tok.to_string());
        }
        rest = &rest[i + " merged".len()..];
    }
    subject
        .split_once(" merged")
        .and_then(|(head, _)| is_id(head).then(|| head.to_string()))
}

/// "G21-S2: ..." or "G21-S2 review fixes: ..." -> the ID (never a merge commit a lane picked up).
pub fn lane_id(subject: &str) -> Option<String> {
    if subject.contains(" merged") {
        return None;
    }
    let head = subject.split_whitespace().next()?.trim_end_matches(':');
    is_id(head).then(|| head.to_string())
}

pub struct Inputs<'a> {
    pub integration: &'a [Commit],
    pub lane_refs: &'a [Ref],
    pub kimi_refs: &'a [Ref],
    pub reviews: &'a [(String, Option<DateTime<Utc>>)],
    pub agents: &'a [Agent],
    pub kimi_runs: &'a [KimiRun],
    pub cutoff: DateTime<Utc>,
}

pub fn build(i: &Inputs) -> Vec<Slice> {
    let mut map: BTreeMap<String, Slice> = BTreeMap::new();
    let entry = |map: &mut BTreeMap<String, Slice>, id: &str| {
        map.entry(id.to_string()).or_insert_with(|| Slice {
            id: id.to_string(),
            stage: Stage::Briefed,
            who: String::new(),
            brief: None,
            lane: None,
            review: None,
            merge: None,
            active: None,
            updated: None,
        });
    };
    let touch = |s: &mut Slice, t: Option<DateTime<Utc>>| {
        if t > s.updated {
            s.updated = t;
        }
    };
    let step = |sha: &str, subject: &str, when: Option<DateTime<Utc>>| Step {
        sha: sha.to_string(),
        subject: subject.to_string(),
        when,
    };
    // Oldest first so later events win.
    for c in i.integration.iter().rev() {
        for id in brief_ids(&c.subject) {
            entry(&mut map, &id);
            let s = map.get_mut(&id).unwrap();
            s.brief = Some(step(&c.sha, &c.subject, c.when));
            touch(s, c.when);
        }
        if let Some(id) = merged_id(&c.subject) {
            entry(&mut map, &id);
            let s = map.get_mut(&id).unwrap();
            s.merge = Some(step(&c.sha, &c.subject, c.when));
            s.stage = s.stage.max(if c.pushed { Stage::Pushed } else { Stage::Merged });
            touch(s, c.when);
        } else if let Some(id) = c
            .subject
            .split_whitespace()
            .next()
            .map(|h| h.trim_end_matches(':'))
            .filter(|h| is_id(h))
            .map(str::to_string)
        {
            // A slice's own commit in the integration history means its work landed, whatever the merge said:
            // early slices were committed straight onto the branch ("G21-S3B: ..."), or merged with the word in
            // parentheses ("G20-R2T: ... (Kimi 824075e, merged)"), or cherry-picked into a successor.
            entry(&mut map, &id);
            let s = map.get_mut(&id).unwrap();
            if s.lane.is_none() {
                s.lane = Some(step(&c.sha, &c.subject, c.when));
            }
            if s.merge.is_none() {
                s.merge = Some(step(&c.sha, &c.subject, c.when));
            }
            s.stage = s.stage.max(if c.pushed { Stage::Pushed } else { Stage::Merged });
            touch(s, c.when);
        }
    }
    for (refs, who) in [(i.lane_refs, "claude"), (i.kimi_refs, "kimi")] {
        for r in refs {
            if r.when.is_some_and(|t| t < i.cutoff) {
                continue;
            }
            let Some(id) = lane_id(&r.subject) else { continue };
            entry(&mut map, &id);
            let s = map.get_mut(&id).unwrap();
            s.lane = Some(step(&r.sha, &r.subject, r.when));
            s.who = who.to_string();
            s.stage = s.stage.max(Stage::Built);
            touch(s, r.when);
        }
    }
    let ids: Vec<String> = map.keys().cloned().collect();
    for (key, when) in i.reviews {
        for id in ids.iter().filter(|id| review_key(id) == *key) {
            let s = map.get_mut(id).unwrap();
            if s.lane.is_some() || s.merge.is_some() {
                s.review = Some((format!("{key}_review.md"), *when));
                s.stage = s.stage.max(Stage::Reviewed);
                touch(s, *when);
            }
        }
    }
    for a in i.agents.iter().filter(|a| a.status == AgentStatus::Running) {
        for id in ids.iter().filter(|id| mentions(&a.description, id)) {
            let s = map.get_mut(id).unwrap();
            s.active = Some(a.role().to_string());
            if s.stage == Stage::Briefed && a.role() == "lane" {
                s.stage = Stage::Building;
                s.who = "claude".into();
            }
        }
    }
    for k in i.kimi_runs.iter().filter(|k| k.running) {
        entry(&mut map, &k.slice);
        let s = map.get_mut(&k.slice).unwrap();
        s.active = Some("kimi".into());
        s.who = "kimi".into();
        if s.stage == Stage::Briefed {
            s.stage = Stage::Building;
        }
    }
    let mut out: Vec<Slice> = map
        .into_values()
        .filter(|s| s.active.is_some() || s.stage != Stage::Pushed || s.updated.is_some_and(|t| t >= i.cutoff))
        .collect();
    out.sort_by(|a, b| {
        b.active
            .is_some()
            .cmp(&a.active.is_some())
            .then(a.stage.cmp(&b.stage))
            .then(b.updated.cmp(&a.updated))
    });
    out
}

/// Does the description name this ID as a whole word ("Lane G21-S2 ...", "Merge G30-W3 ...")?
pub fn mentions(desc: &str, id: &str) -> bool {
    desc.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .any(|w| w == id)
}

pub fn review_files(ops: &std::path::Path) -> Vec<(String, Option<DateTime<Utc>>)> {
    let Ok(d) = std::fs::read_dir(ops) else { return vec![] };
    d.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let key = name.strip_suffix("_review.md")?.to_lowercase();
            Some((key, super::mtime(&e.path())))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn ids() {
        for ok in ["G28-E6B", "D1", "G29-K2", "W4", "G21-S3E", "A1"] {
            assert!(is_id(ok), "{ok}");
        }
        for bad in ["Agents", "merged", "G28-", "e6b", "MPFB2x", "G-E1", "Kimi", "ABC1"] {
            assert!(!is_id(bad), "{bad}");
        }
        assert_eq!(review_key("G28-E6B"), "e6b");
        assert_eq!(review_key("D1"), "d1");
    }

    #[test]
    fn subjects() {
        assert_eq!(
            brief_ids(
                "Agents: G28-E3C (opened flurry bypasses the lock) and G29-K2 (drill_roster pickups) Kimi briefs"
            ),
            vec!["G28-E3C", "G29-K2"]
        );
        assert_eq!(
            brief_ids("Agents: D1 (version 0.1.0-alpha end to end) Kimi brief"),
            vec!["D1"]
        );
        assert_eq!(merged_id("D1 merged (Kimi 7ac0beb): version"), Some("D1".into()));
        assert_eq!(merged_id("G30-W3 merged: the Sump block plan"), Some("G30-W3".into()));
        assert_eq!(merged_id("Alpha 0.1 plan merged"), None);
        assert_eq!(
            merged_id("Alpha 0.1 plan (map option B chosen) and G30-W1 merged: the study"),
            Some("G30-W1".into())
        );
        assert_eq!(lane_id("G21-S2: MPFB2 pinned"), Some("G21-S2".into()));
        assert_eq!(lane_id("G21-S2 review fixes: the Scalder head"), Some("G21-S2".into()));
        assert_eq!(lane_id("G21-S1 merged: the Latcher"), None);
        assert_eq!(lane_id("Docs: the methodology"), None);
    }

    fn commit(sha: &str, subject: &str, pushed: bool) -> Commit {
        Commit {
            sha: sha.into(),
            when: Some(Utc::now()),
            subject: subject.into(),
            pushed,
        }
    }

    #[test]
    fn stages_from_artefacts() {
        let integ = vec![
            commit("m2", "G30-W3 merged: plan", false),
            commit("m1", "D1 merged (Kimi 7ac0beb): version", true),
            commit("b2", "Agents: G28-E3C (x) and G29-K2 (y) Kimi briefs", true),
            commit("b1", "Agents: D1 (v) Kimi brief", true),
        ];
        let kimi = vec![Ref {
            sha: "a23db0e".into(),
            subject: "G28-E3C: lock".into(),
            when: Some(Utc::now()),
        }];
        let reviews = vec![("e3c".to_string(), Some(Utc::now()))];
        let runs = vec![KimiRun {
            slice: "G29-K2".into(),
            running: true,
            exit_code: None,
            wall_s: None,
            finished: None,
            accepted: None,
            last: String::new(),
        }];
        let s = build(&Inputs {
            integration: &integ,
            lane_refs: &[],
            kimi_refs: &kimi,
            reviews: &reviews,
            agents: &[],
            kimi_runs: &runs,
            cutoff: Utc::now() - Duration::days(3),
        });
        let get = |id: &str| s.iter().find(|x| x.id == id).unwrap();
        assert_eq!(get("D1").stage, Stage::Pushed);
        assert_eq!(get("G30-W3").stage, Stage::Merged);
        assert_eq!(get("G28-E3C").stage, Stage::Reviewed);
        assert_eq!(get("G28-E3C").who, "kimi");
        assert_eq!(
            get("G28-E3C").review.as_ref().map(|r| r.0.as_str()),
            Some("e3c_review.md")
        );
        assert_eq!(get("G28-E3C").subject(), "G28-E3C: lock");
        assert_eq!(get("D1").brief.as_ref().map(|b| b.sha.as_str()), Some("b1"));
        assert_eq!(get("D1").subject(), "D1 merged (Kimi 7ac0beb): version");
        assert_eq!(get("G29-K2").stage, Stage::Building);
        assert_eq!(get("G29-K2").active.as_deref(), Some("kimi"));
        assert_eq!(s[0].id, "G29-K2", "active slices sort first");
    }

    #[test]
    fn a_slice_commit_on_the_integration_branch_means_it_landed() {
        // Newest first, as git log gives them: the early conventions, with no "<ID> merged" subject.
        let integ = vec![
            commit("9ece55b", "G21-S3B review fixes; S3 done in STATUS", true),
            commit("8bda93a", "G21-S3B: close out the Foreman and Stoker", true),
            commit("898816e", "G20-R2T: stopping power (Kimi 824075e, merged)", false),
            commit("46d4ac5", "Agents: G20-R7 (Kimi) and G21-S3B (Claude) briefs", true),
        ];
        let kimi = vec![Ref {
            sha: "824075e".into(),
            subject: "G20-R2T: cover stopping power".into(),
            when: Some(Utc::now()),
        }];
        let s = build(&Inputs {
            integration: &integ,
            lane_refs: &[],
            kimi_refs: &kimi,
            reviews: &[],
            agents: &[],
            kimi_runs: &[],
            cutoff: Utc::now() - Duration::days(30),
        });
        let get = |id: &str| s.iter().find(|x| x.id == id).unwrap();
        assert_eq!(get("G21-S3B").stage, Stage::Pushed);
        assert_eq!(
            get("G21-S3B").merge.as_ref().map(|m| m.sha.as_str()),
            Some("8bda93a"),
            "the first landed commit stands for the merge"
        );
        assert_eq!(get("G20-R2T").stage, Stage::Merged, "on the branch, not yet on origin");
        assert_eq!(
            get("G20-R2T").lane.as_ref().map(|l| l.sha.as_str()),
            Some("824075e"),
            "the Kimi lane commit wins over the landed copy"
        );
        assert_eq!(get("G20-R7").stage, Stage::Briefed, "a brief alone has not landed");
    }

    #[test]
    fn a_slice_pushed_ten_days_ago_still_counts_as_done() {
        let cfg = crate::config::Config::default();
        let now = Utc::now();
        let merged = |id: &str, days: i64| Commit {
            sha: format!("{id}x"),
            when: Some(now - Duration::days(days)),
            subject: format!("{id} merged: done"),
            pushed: true,
        };
        let commits = [merged("G30-W1", 10), merged("G28-E1", 1)];
        let slices = build(&Inputs {
            integration: &commits,
            lane_refs: &[],
            kimi_refs: &[],
            reviews: &[],
            agents: &[],
            kimi_runs: &[],
            cutoff: cfg.plan_horizon(now),
        });
        let w1 = slices.iter().find(|s| s.id == "G30-W1").expect("kept past recent_days");
        assert_eq!(w1.stage, Stage::Pushed);
        let snap = crate::model::Snapshot {
            slices,
            ..Default::default()
        };
        let c = crate::derive::Cockpit::build(&snap, &cfg.areas);
        assert_eq!(crate::derive::work::counts(&c.tiles).0, 2, "both count as done");
        assert!(c.areas.iter().any(|a| a.name == "maps and kits"), "and stay on the map");
    }
}
