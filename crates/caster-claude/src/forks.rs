//! Forks in a transcript: the leaves of the `uuid` / `parentUuid` tree.
//!
//! Every line with a `uuid` is a node; its parent is `parentUuid`, or `logicalParentUuid` where a compaction
//! started a new root (so a compaction is not a fork). Sidechain lines are left out. A conversation that went
//! one way has one leaf; two copies of an agent writing on (the fork mistake of architecture §13), or a rewind,
//! leave two or more.
//!
//! Bookkeeping lines (progress, system notes) can end a branch of their own, so each raw leaf is walked up to
//! its nearest user or assistant line, and a leaf that is an ancestor of another leaf is dropped. A leaf's depth
//! is the number of user and assistant lines above it.

use crate::util::{display_path, json_lines, parse_time};
use caster_contracts::measure::{ForkLeaf, ForkReport};
use chrono::{DateTime, Utc};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

struct Node {
    parent: Option<String>,
    talk: bool,
    when: Option<DateTime<Utc>>,
}

pub fn analyse(path: &Path) -> ForkReport {
    let mut report = ForkReport::default();
    report.path = display_path(path);
    let Ok(lines) = json_lines(path) else {
        return report;
    };
    let mut nodes: HashMap<String, Node> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for v in &lines {
        if v["isSidechain"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(uuid) = v["uuid"].as_str().filter(|u| !u.is_empty()) else {
            continue;
        };
        let parent = v["parentUuid"]
            .as_str()
            .or(v["logicalParentUuid"].as_str())
            .filter(|p| !p.is_empty() && *p != uuid)
            .map(String::from);
        let kind = v["type"].as_str().unwrap_or("");
        let node = Node {
            parent,
            talk: kind == "user" || kind == "assistant",
            when: v["timestamp"].as_str().and_then(parse_time),
        };
        if nodes.insert(uuid.to_string(), node).is_none() {
            order.push(uuid.to_string());
        }
    }
    let parents: HashSet<&str> = nodes.values().filter_map(|n| n.parent.as_deref()).collect();
    // The ancestors of a node, nearest first, stopping at a missing parent or a cycle.
    let ancestors = |id: &str| {
        let mut out = Vec::new();
        let mut seen = HashSet::from([id.to_string()]);
        let mut cur = nodes.get(id).and_then(|n| n.parent.clone());
        while let Some(p) = cur {
            if !nodes.contains_key(&p) || !seen.insert(p.clone()) {
                break;
            }
            cur = nodes[&p].parent.clone();
            out.push(p);
        }
        out
    };
    // Raw leaves walked up to their nearest conversation line.
    let mut leaves: BTreeSet<(usize, String)> = BTreeSet::new();
    let index: HashMap<&str, usize> = order.iter().enumerate().map(|(i, u)| (u.as_str(), i)).collect();
    for id in order.iter().filter(|id| !parents.contains(id.as_str())) {
        let talk = std::iter::once(id.clone()).chain(ancestors(id)).find(|u| nodes[u].talk);
        if let Some(t) = talk {
            leaves.insert((index[t.as_str()], t));
        }
    }
    let above: HashSet<String> = leaves.iter().flat_map(|(_, id)| ancestors(id)).collect();
    report.leaves = leaves
        .into_iter()
        .filter(|(_, id)| !above.contains(id))
        .map(|(_, id)| {
            let mut leaf = ForkLeaf::default();
            leaf.depth = u32::try_from(ancestors(&id).iter().filter(|a| nodes[*a].talk).count()).unwrap_or(u32::MAX);
            leaf.last = nodes[&id].when;
            leaf.uuid = id;
            leaf
        })
        .collect();
    report
        .leaves
        .sort_by(|a, b| a.last.cmp(&b.last).then(a.uuid.cmp(&b.uuid)));
    report.forks = u32::try_from(report.leaves.len().saturating_sub(1)).unwrap_or(u32::MAX);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/transcripts")
            .join(name)
    }

    #[test]
    fn claude_forks_leaves_of_a_forked_transcript() {
        let r = analyse(&fixture("forked.jsonl"));
        assert_eq!(r.forks, 1);
        let leaves: Vec<(&str, u32)> = r.leaves.iter().map(|l| (l.uuid.as_str(), l.depth)).collect();
        assert_eq!(
            leaves,
            [("c1", 3), ("d2", 4)],
            "oldest first; progress and system lines end no branch"
        );
        assert_eq!(r.leaves[1].last, parse_time("2026-11-01T11:05:00Z"));
    }

    #[test]
    fn claude_forks_one_leaf_when_linear_and_across_a_compaction() {
        let r = analyse(&fixture("lane.jsonl"));
        assert_eq!((r.forks, r.leaves.len()), (0, 1));
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("compacted.jsonl");
        std::fs::write(
            &f,
            r#"{"type":"user","uuid":"a","parentUuid":null}
{"type":"assistant","uuid":"b","parentUuid":"a"}
{"type":"system","subtype":"compact_boundary","uuid":"c","parentUuid":null,"logicalParentUuid":"b"}
{"type":"user","uuid":"d","parentUuid":"c"}
{"type":"assistant","uuid":"e","parentUuid":"d"}
{"type":"assistant","uuid":"x","parentUuid":"e","isSidechain":true}
{"type":"assistant","uuid":"loop1","parentUuid":"loop2"}
{"type":"assistant","uuid":"loop2","parentUuid":"loop1"}
"#,
        )
        .unwrap();
        let r = analyse(&f);
        assert_eq!(r.leaves.len(), 1, "{:?}", r.leaves);
        assert_eq!(r.leaves[0].uuid, "e");
        assert_eq!(r.leaves[0].depth, 3);
        assert_eq!(analyse(Path::new("no-such.jsonl")).leaves.len(), 0);
    }
}
