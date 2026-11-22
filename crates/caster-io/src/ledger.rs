//! The append-only ledger, `<ops>/ledger.jsonl` (architecture §6.5): locked appends of 4 KiB or less, reads,
//! offsets and rotation.
//!
//! Each append is one `write` of a whole line, made under the ops-dir lock, so concurrent writers never
//! interleave and readers never need the lock. A short write is completed under the same lock, and an append that
//! fails is cut back off, so no torn line stays in the file. At 64 MiB the file is renamed to `ledger.<yyyy-mm>.jsonl`
//! (`ledger.<yyyy-mm>.<n>.jsonl` for a second rotation in a month); [`Ledger::read`] reads the rotated files too.

use crate::err;
use crate::opsfs::{self, OpsLock};
use caster_contracts::ledger::{Event, LedgerLine, Source};
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The longest line an append writes, newline included (architecture §5).
pub const MAX_LINE_BYTES: usize = 4096;

/// The size at which the ledger rotates (architecture §6.5).
pub const ROTATE_BYTES: u64 = 64 * 1024 * 1024;

const FILE: &str = "ledger.jsonl";

/// Which lines a read returns. The default returns every line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Filter {
    /// Only these kinds (`Event::kind`), when not empty.
    pub kinds: Vec<String>,
    /// Only lines about this slice ID.
    pub id: Option<String>,
    pub since: Option<DateTime<Utc>>,
    /// At most this many lines, the newest kept.
    pub limit: Option<usize>,
}

impl Filter {
    /// Whether a line passes the kind, ID and time conditions (`limit` applies to a whole read).
    pub fn matches(&self, line: &LedgerLine) -> bool {
        if !self.kinds.is_empty() && !self.kinds.iter().any(|k| k == line.event.kind()) {
            return false;
        }
        if let Some(since) = self.since
            && line.ts < since
        {
            return false;
        }
        match &self.id {
            None => true,
            Some(id) => about(&line.event, id),
        }
    }
}

/// Whether an event names a slice: its `id`, or one of its `ids`.
fn about(event: &Event, id: &str) -> bool {
    let Ok(Value::Object(v)) = serde_json::to_value(event) else {
        return false;
    };
    v.get("id").and_then(Value::as_str) == Some(id)
        || v.get("ids")
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|x| x.as_str() == Some(id)))
}

/// A project's ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    dir: PathBuf,
    rotate_at: u64,
}

impl Ledger {
    /// The ledger of an ops dir. Nothing is created until the first append.
    pub fn open(ops_dir: &Path) -> Result<Self, CasterError> {
        if ops_dir.exists() && !ops_dir.is_dir() {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("the ops dir {} is not a directory", ops_dir.display()),
            ));
        }
        Ok(Self {
            dir: ops_dir.to_path_buf(),
            rotate_at: ROTATE_BYTES,
        })
    }

    /// Rotates at another size (tests use a small one).
    pub fn with_rotation_at(mut self, bytes: u64) -> Self {
        self.rotate_at = bytes.max(1);
        self
    }

    /// The live file, `<ops>/ledger.jsonl`.
    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    /// Appends one line under the ops-dir lock, stamped with the current version and time.
    pub fn append(&self, ev: Event, src: Source) -> Result<(), CasterError> {
        self.append_line(&LedgerLine::new(Utc::now(), src, ev))
    }

    /// Appends one line with a given time (callers with an injected clock).
    pub fn append_at(&self, ts: DateTime<Utc>, ev: Event, src: Source) -> Result<(), CasterError> {
        self.append_line(&LedgerLine::new(ts, src, ev))
    }

    /// Appends a whole line under the ops-dir lock. A line over [`MAX_LINE_BYTES`] is refused (`IO`).
    pub fn append_line(&self, line: &LedgerLine) -> Result<(), CasterError> {
        let text = encode(line)?;
        let lock = opsfs::lock(&self.dir)?;
        self.write_held(&lock, &text)
    }

    /// [`Ledger::append_line`] for a caller that already holds this ops dir's lock.
    pub fn append_line_held(&self, lock: &OpsLock, line: &LedgerLine) -> Result<(), CasterError> {
        if lock.dir() != self.dir {
            return Err(CasterError::new(
                ErrorCode::Internal,
                "the lock held is not this ledger's ops dir lock",
            ));
        }
        let text = encode(line)?;
        self.write_held(lock, &text)
    }

    fn write_held(&self, _lock: &OpsLock, text: &str) -> Result<(), CasterError> {
        let path = self.path();
        if let Ok(meta) = fs::metadata(&path)
            && meta.len() > 0
            && meta.len() + text.len() as u64 > self.rotate_at
        {
            // Best effort: a rename that another process blocks (Windows) is retried on the next append, and
            // the event is written either way.
            let _ = self.rotate(&path);
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| err::io("cannot open", &path, &e))?;
        // Under the lock no other writer moves the end, so a failed append can be cut back off.
        let before = f.metadata().map(|m| m.len()).ok();
        if let Err(e) = f.write_all(text.as_bytes()) {
            drop(f);
            if let Some(len) = before {
                // An append-only handle may not truncate (Windows), hence a second, writable one.
                let _ = OpenOptions::new().write(true).open(&path).and_then(|g| g.set_len(len));
            }
            return Err(err::io("cannot append to", &path, &e));
        }
        Ok(())
    }

    /// Renames the live file to the first free `ledger.<yyyy-mm>[.<n>].jsonl`.
    fn rotate(&self, live: &Path) -> Result<(), CasterError> {
        let month = Utc::now().format("%Y-%m").to_string();
        let mut target = self.dir.join(format!("ledger.{month}.jsonl"));
        let mut n = 1;
        while target.exists() {
            target = self.dir.join(format!("ledger.{month}.{n}.jsonl"));
            n += 1;
        }
        fs::rename(live, &target).map_err(|e| err::io("cannot rotate", live, &e))
    }

    /// The ledger files, oldest first: the rotated ones in order, then the live one.
    pub fn files(&self) -> Vec<PathBuf> {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"^ledger\.(\d{4})-(\d{2})(?:\.(\d+))?\.jsonl$").expect("valid regex"));
        let mut rotated: Vec<((u32, u32, u32), PathBuf)> = fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        let c = re.captures(&name)?;
                        let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                        Some(((num(1), num(2), num(3)), e.path()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        rotated.sort();
        let mut files: Vec<PathBuf> = rotated.into_iter().map(|(_, p)| p).collect();
        let live = self.path();
        if live.is_file() {
            files.push(live);
        }
        files
    }

    pub fn read(&self, f: &Filter) -> Result<Vec<LedgerLine>, CasterError> {
        let mut out = Vec::new();
        for file in self.files() {
            let bytes = match fs::read(&file) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(err::io("cannot read", &file, &e)),
            };
            out.extend(parse_lines(&bytes).0.into_iter().filter(|l| f.matches(l)));
        }
        if let Some(limit) = f.limit
            && out.len() > limit
        {
            out.drain(..out.len() - limit);
        }
        Ok(out)
    }

    /// The lines from a byte offset on, and the offset after them.
    ///
    /// Only whole lines are returned: a line still being written is left for the next read. An offset past the
    /// end of the live file (it was rotated) reads from the start of the new one. Lines that do not parse are
    /// skipped.
    pub fn read_from(&self, offset: u64) -> Result<(Vec<LedgerLine>, u64), CasterError> {
        let path = self.path();
        let mut f = match fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
            Err(e) => return Err(err::io("cannot read", &path, &e)),
        };
        let len = f.metadata().map_err(|e| err::io("cannot read", &path, &e))?.len();
        let start = if offset > len { 0 } else { offset };
        f.seek(SeekFrom::Start(start))
            .map_err(|e| err::io("cannot read", &path, &e))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| err::io("cannot read", &path, &e))?;
        let (lines, consumed) = parse_lines(&buf);
        Ok((lines, start + consumed as u64))
    }
}

/// One line of JSON with its newline, refused when over [`MAX_LINE_BYTES`].
fn encode(line: &LedgerLine) -> Result<String, CasterError> {
    let mut text = serde_json::to_string(line)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "a ledger line does not serialise"))?;
    text.push('\n');
    if text.len() > MAX_LINE_BYTES {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!(
                "a {} ledger line of {} bytes is over the {MAX_LINE_BYTES}-byte limit",
                line.event.kind(),
                text.len()
            ),
        ));
    }
    Ok(text)
}

/// The parsed whole lines of a buffer and the bytes they span (a trailing partial line is not consumed).
fn parse_lines(buf: &[u8]) -> (Vec<LedgerLine>, usize) {
    let end = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let lines = buf[..end]
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        .filter_map(|l| serde_json::from_slice::<LedgerLine>(l).ok())
        .collect();
    (lines, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::ledger::{AskAdded, MergedEvent, RecoveredEvent, Role};
    use std::collections::BTreeMap;

    fn ask(n: u32, title: String) -> Event {
        let mut a = AskAdded::default();
        a.n = n;
        a.title = title;
        Event::AskAdded(a)
    }

    fn merged(id: &str) -> Event {
        let mut m = MergedEvent::default();
        m.id = id.into();
        m.sha = "9c1e2d4".into();
        Event::Merged(m)
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn io_ledger_eight_threads_append_without_torn_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path().join("ops");
        let threads = 8;
        let per_thread = 1000;
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let ops = ops.clone();
                std::thread::spawn(move || {
                    let ledger = Ledger::open(&ops).unwrap();
                    // Lines of 2 to 3.5 KiB, so a torn or interleaved write would show.
                    let pad = "x".repeat(2000 + t * 200);
                    for i in 0..per_thread {
                        let title = format!("t{t} {pad}");
                        ledger
                            .append(ask(i as u32, title), Source::cli("ask.add", Role::Orchestrator))
                            .unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let ledger = Ledger::open(&ops).unwrap();
        let raw = fs::read_to_string(ledger.path()).unwrap();
        assert_eq!(raw.lines().count(), threads * per_thread);
        let lines = ledger.read(&Filter::default()).unwrap();
        assert_eq!(lines.len(), threads * per_thread, "every line parses");
        let mut seen: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for l in &lines {
            let Event::AskAdded(a) = &l.event else {
                panic!("unexpected event")
            };
            let thread = a.title.split(' ').next().unwrap().to_string();
            seen.entry(thread).or_default().push(a.n);
        }
        assert_eq!(seen.len(), threads);
        for (thread, ns) in seen {
            let expect: Vec<u32> = (0..per_thread as u32).collect();
            assert_eq!(ns, expect, "{thread} wrote its lines in order, none lost");
        }
    }

    #[test]
    fn io_ledger_filters_by_kind_id_time_and_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        let src = Source::cli("merge.finish", Role::Merger);
        ledger
            .append_at(at("2026-11-01T10:00:00Z"), merged("G1-S1"), src.clone())
            .unwrap();
        ledger
            .append_at(at("2026-11-01T11:00:00Z"), merged("G1-S2"), src.clone())
            .unwrap();
        let mut rec = RecoveredEvent::default();
        rec.ids = vec!["G1-S2".into(), "G1-S3".into()];
        rec.action = "relaunch".into();
        ledger
            .append_at(at("2026-11-01T12:00:00Z"), Event::Recovered(rec), src.clone())
            .unwrap();
        ledger
            .append_at(at("2026-11-01T13:00:00Z"), ask(1, "q".into()), src)
            .unwrap();

        let ids =
            |f: &Filter| -> Vec<&'static str> { ledger.read(f).unwrap().iter().map(|l| l.event.kind()).collect() };
        assert_eq!(ids(&Filter::default()).len(), 4);
        let by_kind = Filter {
            kinds: vec!["merged".into()],
            ..Filter::default()
        };
        assert_eq!(ids(&by_kind), ["merged", "merged"]);
        let by_id = Filter {
            id: Some("G1-S2".into()),
            ..Filter::default()
        };
        assert_eq!(ids(&by_id), ["merged", "recovered"]);
        let since = Filter {
            since: Some(at("2026-11-01T11:30:00Z")),
            ..Filter::default()
        };
        assert_eq!(ids(&since), ["recovered", "ask.added"]);
        let limit = Filter {
            limit: Some(1),
            ..Filter::default()
        };
        assert_eq!(ids(&limit), ["ask.added"], "the newest kept");
        let first = &ledger.read(&by_kind).unwrap()[0];
        assert!(matches!(&first.event, Event::Merged(MergedEvent { id, .. }) if id == "G1-S1"));
    }

    #[test]
    fn io_ledger_rotates_and_reads_rotated_files() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap().with_rotation_at(600);
        let src = Source::import();
        for i in 0..12 {
            ledger.append(ask(i, "rotation".into()), src.clone()).unwrap();
        }
        let files = ledger.files();
        assert!(files.len() >= 3, "{files:?}");
        assert!(files.last().unwrap().ends_with(FILE));
        let names: Vec<String> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(
            names[0].starts_with("ledger.") && names[0].ends_with(".jsonl"),
            "{names:?}"
        );
        let ns: Vec<u32> = ledger
            .read(&Filter::default())
            .unwrap()
            .iter()
            .map(|l| match &l.event {
                Event::AskAdded(a) => a.n,
                _ => u32::MAX,
            })
            .collect();
        assert_eq!(
            ns,
            (0..12).collect::<Vec<_>>(),
            "all lines, oldest first, across rotations"
        );
    }

    #[test]
    fn io_ledger_skips_legacy_executor_role_and_keeps_unknown_run() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        fs::write(
            ledger.path(),
            "{\"v\":1,\"ts\":\"2026-11-01T00:00:00Z\",\"src\":{\"cli\":\"run\",\"role\":\"lane\"},\"kind\":\"executor.run\",\"id\":\"G1-S1\"}\n\
             {\"v\":1,\"ts\":\"2026-11-01T00:00:01Z\",\"src\":{\"cli\":\"run\",\"role\":\"executor\"},\"kind\":\"executor.run\",\"id\":\"G1-S2\"}\n\
             {\"v\":1,\"ts\":\"2026-11-01T00:00:02Z\",\"src\":{\"import\":true},\"kind\":\"merged\",\"id\":\"G1-S3\"}\n",
        )
        .unwrap();
        let (lines, _) = ledger.read_from(0).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].event, Event::Other);
        assert!(matches!(&lines[1].event, Event::Merged(m) if m.id == "G1-S3"));
    }

    #[test]
    fn io_ledger_read_from_offsets_skip_partial_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        assert_eq!(ledger.read_from(0).unwrap(), (Vec::new(), 0));
        ledger.append(merged("G1-S1"), Source::import()).unwrap();
        let (lines, off) = ledger.read_from(0).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(off, fs::metadata(ledger.path()).unwrap().len());
        // A writer mid-line: nothing new is consumed until the line ends.
        let mut f = OpenOptions::new().append(true).open(ledger.path()).unwrap();
        f.write_all(b"{\"v\":1,\"kind\":\"merged\"").unwrap();
        assert_eq!(ledger.read_from(off).unwrap(), (Vec::new(), off));
        f.write_all(b",\"id\":\"G1-S2\"}\n").unwrap();
        let (more, off2) = ledger.read_from(off).unwrap();
        assert_eq!(more.len(), 1);
        assert!(off2 > off);
        // After a rotation the old offset is past the end: reading restarts at the new file.
        let (from_start, _) = ledger.read_from(off2 + 10_000).unwrap();
        assert_eq!(from_start.len(), 2);
    }

    #[test]
    fn io_ledger_refuses_oversized_lines_and_foreign_locks() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path()).unwrap();
        let e = ledger.append(ask(1, "y".repeat(5000)), Source::import()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Io);
        assert!(!ledger.path().exists());
        let other = tmp.path().join("other");
        let lock = opsfs::lock(&other).unwrap();
        let line = LedgerLine::new(Utc::now(), Source::import(), merged("G1-S1"));
        assert!(ledger.append_line_held(&lock, &line).is_err());
        drop(lock);
        let own = opsfs::lock(tmp.path()).unwrap();
        ledger.append_line_held(&own, &line).unwrap();
        assert_eq!(ledger.read(&Filter::default()).unwrap().len(), 1);
    }
}
