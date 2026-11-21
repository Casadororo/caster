//! Studies: the legacy fallback behind `ids.legacy_studies` (architecture §3.2). A study is an integration commit
//! that plans slices in prose ("option B slices W3-W11", "8 slices (E1 ..."), read with its body over the plan
//! horizon. One git call, made again when the branch head moves and at least hourly (the horizon moves too); a call
//! that fails keeps the last result and is tried again later. Ported from the legacy terminal UI's `sources/studies.rs`.

use caster_core::conventions::{CommitKind, Conventions};
use caster_core::ids::IdGrammar;
use caster_io::gitx::Git;
use caster_io::text::parse_time;
use chrono::{DateTime, Utc};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// What a study commit says, as a case-insensitive git `--grep -E` pattern: "slices E1-E8" or "8 slices".
const GREP: &str = "[Ss][Ll][Ii][Cc][Ee][Ss] [A-Za-z]+[0-9]+-[A-Za-z]*[0-9]+|[0-9]+ [Ss][Ll][Ii][Cc][Ee][Ss]";
/// Read again at least this often, even on the same head.
const REREAD: Duration = Duration::from_secs(3600);
/// After a failed call, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(30);
/// The most IDs one range or count may name.
const MAX_SPAN: u32 = 40;

/// "slices W3-W11".
static RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)slices ([A-Z]+)(\d+)-[A-Z]*(\d+)").expect("range compiles"));
/// "8 slices (E1 ...".
static COUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\d+) slices \(([A-Z]+)1\b").expect("count compiles"));

/// One study commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StudyCommit {
    pub sha: String,
    pub when: Option<DateTime<Utc>>,
    pub subject: String,
    pub body: String,
}

/// The study commits of a branch, kept between calls.
#[derive(Debug, Default)]
pub struct StudyReader {
    /// The head the last good read was made at, and when.
    head: String,
    read_at: Option<Instant>,
    failed_at: Option<Instant>,
    studies: Vec<StudyCommit>,
}

impl StudyReader {
    /// The study commits on `branch` over `days`, kept while `head` stays the same (for up to an hour). `git` is
    /// the repository handle; `None` (no repository) counts as a failed read.
    pub fn read(&mut self, git: Option<&Git>, branch: &str, head: &str, days: i64) -> Vec<StudyCommit> {
        let due = head != self.head || self.read_at.is_none_or(|t| t.elapsed() >= REREAD);
        let resting = self.failed_at.is_some_and(|t| t.elapsed() < RETRY);
        if !head.is_empty() && due && !resting {
            let log = git.ok_or(()).and_then(|g| {
                g.log(&format!("refs/heads/{branch}"), Some(GREP), Some(days))
                    .map_err(|_| ())
            });
            match log {
                Ok(commits) => {
                    self.studies = commits
                        .into_iter()
                        .map(|c| StudyCommit {
                            sha: c.sha,
                            when: c.when,
                            subject: c.subject,
                            body: c.body,
                        })
                        .collect();
                    self.head = head.to_string();
                    self.read_at = Some(Instant::now());
                    self.failed_at = None;
                }
                Err(()) => self.failed_at = Some(Instant::now()),
            }
        }
        self.studies.clone()
    }

    /// Opens the repository at `repo` and reads (see [`StudyReader::read`]).
    pub fn read_at(&mut self, repo: &Path, branch: &str, head: &str, days: i64) -> Vec<StudyCommit> {
        let git = Git::open(repo).ok();
        self.read(git.as_ref(), branch, head, days)
    }
}

/// `%h US %cI US %s US %b RS` records (the legacy terminal UI's study log format).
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

/// Slice IDs that reached a stage in these subjects, by the commit templates: briefed, built on a lane, merged or
/// planned. Free text names nothing.
pub fn known_ids<'a>(c: &Conventions, subjects: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in subjects {
        let ids: Vec<String> = match c.classify(s, &[]) {
            CommitKind::Brief { ids } | CommitKind::Plan { ids } => ids.into_iter().map(|i| i.raw).collect(),
            CommitKind::Lane { id } | CommitKind::Merge { id, .. } => vec![id.raw],
            _ => Vec::new(),
        };
        for id in ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// The IDs a study plans: "slices W3-W11" and "8 slices (E1 ..." name IDs in the study slice's track (`G30-W3`
/// for a study made by `G30-W1`), or bare (`W3`) when the study slice has no step. Only IDs the grammar accepts
/// are returned, in order, once each.
pub fn planned_ids(study_id: Option<&caster_contracts::ids::SliceId>, text: &str, g: &IdGrammar) -> Vec<String> {
    let prefix = match study_id {
        Some(id) if id.step.is_some() => format!("{}{}", id.track, g.separator()),
        _ => String::new(),
    };
    let mut found: Vec<String> = Vec::new();
    let mut push = |letters: &str, n: u32| {
        let id = format!("{prefix}{}{n}", letters.to_ascii_uppercase());
        if g.is_id(&id) && !found.contains(&id) {
            found.push(id);
        }
    };
    for m in RANGE.captures_iter(text) {
        let (a, b) = (m[2].parse::<u32>().unwrap_or(0), m[3].parse::<u32>().unwrap_or(0));
        if b >= a && b - a < MAX_SPAN {
            for n in a..=b {
                push(&m[1], n);
            }
        }
    }
    for m in COUNT.captures_iter(text) {
        let n = m[1].parse::<u32>().unwrap_or(0).min(MAX_SPAN);
        for i in 1..=n {
            push(&m[2], i);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::CommitsSection;

    #[test]
    fn log_records_split_with_bodies() {
        let out = "99e531c\x1f2026-10-30T22:32:09-03:00\x1fG28-E0 merged (claude 99e531c): the study - 8 slices (E1 first)\x1fdocs: slices E1-E8\nand questions\n\x1e\n110e738\x1f2026-10-31T11:19:11-03:00\x1fAlpha plan\x1f\x1e\n";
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
        let got = r.read(None, "main", "new", 30);
        assert_eq!(got.len(), 1, "the last good result stays");
        assert_eq!(r.head, "old", "the new head is not recorded, so it is read again");
        assert!(r.failed_at.is_some(), "and tried again after a rest");
        assert_eq!(r.read(None, "main", "new", 30)[0].sha, kept.sha);
    }

    #[test]
    fn known_ids_come_from_staged_subjects_only() {
        let g = IdGrammar::default();
        let c = Conventions::from_cfg(&CommitsSection::default(), &g).unwrap();
        let k = known_ids(
            &c,
            [
                "Brief G21-S1: the parser",
                "G30-W3 merged (claude 1a2b3c4): the scheduler",
                "G28-E4: a lane commit",
                "Plan W5 waits on question 22",
                "Docs: the UTF8 and SHA256 notes",
            ],
        );
        assert_eq!(k, ["G21-S1", "G30-W3", "G28-E4"]);
    }

    #[test]
    fn state_study_ranges_and_counts_name_ids_in_the_study_track() {
        let g = IdGrammar::default();
        let study = g.parse("G30-W1").unwrap();
        let ids = planned_ids(Some(&study), "Storage study, option B slices W3-W5", &g);
        assert_eq!(ids, ["G30-W3", "G30-W4", "G30-W5"]);
        let ids = planned_ids(None, "the cache study - 3 slices (E1 eviction kinds first)", &g);
        assert_eq!(ids, ["E1", "E2", "E3"]);
        assert!(
            planned_ids(None, "slices W9-W3", &g).is_empty(),
            "a backwards range names nothing"
        );
    }
}
