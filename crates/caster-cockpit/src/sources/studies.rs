//! Studies: the integration commits that plan slices ("option B slices W3-W11", "8 slices (E1 ..."), read with their
//! bodies over the plan horizon. One git call, made again when the branch head moves and at least hourly (the
//! horizon moves too); a call that fails keeps the last result and is tried again later.

use super::pipeline::{brief_ids, lane_id, merged_id};
use super::{parse_time, run};
use crate::model::StudyCommit;
use std::path::Path;
use std::time::{Duration, Instant};

/// What a study commit says, as a git `--grep -E -i` pattern: "slices E1-E8" or "8 slices".
const GREP: &str = "slices [a-z][0-9]+-[a-z]?[0-9]+|[0-9]+ slices";
/// Read again at least this often, even on the same head.
const REREAD: Duration = Duration::from_secs(3600);
/// After a failed call, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct StudyReader {
    /// The head the last good read was made at, and when.
    head: String,
    read_at: Option<Instant>,
    failed_at: Option<Instant>,
    studies: Vec<StudyCommit>,
}

impl StudyReader {
    /// The study commits on `branch` over `days`, kept while `head` stays the same (for up to an hour).
    pub fn read(&mut self, repo: &Path, branch: &str, head: &str, days: i64) -> Vec<StudyCommit> {
        let due = head != self.head || self.read_at.is_none_or(|t| t.elapsed() >= REREAD);
        let resting = self.failed_at.is_some_and(|t| t.elapsed() < RETRY);
        if !head.is_empty() && due && !resting {
            let log = run(
                "git",
                &[
                    "log",
                    "-E",
                    "-i",
                    &format!("--grep={GREP}"),
                    "--format=%h%x1f%cI%x1f%s%x1f%b%x1e",
                    &format!("--since={days}.days"),
                    "-n",
                    "60",
                    branch,
                ],
                Some(repo),
            );
            match log {
                Ok(log) => {
                    self.studies = parse_log(&log);
                    self.head = head.to_string();
                    self.read_at = Some(Instant::now());
                    self.failed_at = None;
                }
                Err(_) => self.failed_at = Some(Instant::now()),
            }
        }
        self.studies.clone()
    }
}

/// `%h US %cI US %s US %b RS` records.
pub fn parse_log(out: &str) -> Vec<StudyCommit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches(['\n', '\r']);
            let mut p = rec.splitn(4, '\x1f');
            let sha = p.next()?.trim().to_string();
            if sha.is_empty() {
                return None;
            }
            Some(StudyCommit {
                sha,
                when: parse_time(p.next()?),
                subject: p.next()?.to_string(),
                body: p.next().unwrap_or("").trim().to_string(),
            })
        })
        .collect()
}

/// Slice IDs that reached a stage in these subjects: briefed, built on a lane, or merged.
pub fn known_ids<'a>(subjects: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in subjects {
        let mut ids = brief_ids(s);
        ids.extend(merged_id(s));
        ids.extend(lane_id(s));
        for id in ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_records_split_with_bodies() {
        let out = "99e531c\x1f2026-10-30T22:32:09-03:00\x1fG28-E0 merged: the study - 8 slices (E1 first)\x1fdocs: slices E1-E8\nand questions\n\x1e\n110e738\x1f2026-10-31T11:19:11-03:00\x1fAlpha plan\x1f\x1e\n";
        let c = parse_log(out);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].sha, "99e531c");
        assert!(c[0].body.contains("slices E1-E8"));
        assert!(c[0].when.is_some());
        assert_eq!(c[1].subject, "Alpha plan");
        assert_eq!(c[1].body, "");
    }

    #[test]
    fn a_failed_read_keeps_the_last_result() {
        let kept = StudyCommit {
            sha: "99e531c".into(),
            when: None,
            subject: "8 slices".into(),
            body: String::new(),
        };
        let mut r = StudyReader {
            head: "old".into(),
            read_at: Some(Instant::now()),
            failed_at: None,
            studies: vec![kept.clone()],
        };
        let nowhere = std::env::temp_dir().join("waggle-no-such-repo").join("x");
        let got = r.read(&nowhere, "main", "new", 30);
        assert_eq!(got.len(), 1, "the last good result stays");
        assert_eq!(r.head, "old", "the new head is not recorded, so it is read again");
        assert!(r.failed_at.is_some(), "and tried again after a rest");
        assert_eq!(r.read(&nowhere, "main", "new", 30)[0].sha, kept.sha);
    }

    #[test]
    fn known_ids_come_from_staged_subjects_only() {
        let k = known_ids([
            "Agents: G21-S1 (the hound) brief",
            "G30-W3 merged: the Sump",
            "G28-E4: a lane commit",
            "Plan: W5 waits on question 22",
        ]);
        assert_eq!(k, ["G21-S1", "G30-W3", "G28-E4"]);
    }
}
