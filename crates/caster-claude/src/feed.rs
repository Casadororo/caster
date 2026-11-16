//! A session's conversation as the `caster.session.feed/1` contract (app.md §2.4, §3.4): the desktop app's Session
//! screen reads it through [`FeedFollower`], which follows the transcript with a [`TranscriptReader`].
//!
//! **Numbering.** An item's `seq` is the byte offset of its transcript line times 1024, plus one, plus its place
//! among that line's items (so no item is 0, and `after(0)` is every item). A transcript only grows, so the number depends on nothing but the item's place in the file: a
//! re-read, a fresh follower, a read that starts mid-file and an older page all give an item the same `seq`. When
//! the transcript shrinks or is replaced it starts a new life and its numbers start over: [`FeedFollower::after`]
//! says so with [`FeedDelta::replaced`], because a new life's numbers can be larger than the old one's.
//!
//! **Pages.** [`FeedFollower::latest`] serves the newest items from what the reader keeps in memory (the last
//! [`FEED_MAX`] items of the transcript's last 16 MiB), [`FeedFollower::after`] the items appended after a `seq`,
//! and [`FeedFollower::before`] an older page, read from the file on demand in growing windows that end at the
//! asked item's line. No call reads more than [`READ_MAX`] bytes of the file at once.
//!
//! **Repeats.** A notification or a queued prompt written twice within ten minutes shows once. A parse that starts
//! mid-file (the reader's first read, an older page, a gap) first reads the lines just before its start, so it
//! drops the same repeats as a parse of the whole file.
//!
//! **Text.** Item text passes [`crate::attach::sanitize`] with its newlines kept: no control character but tab and
//! line feed reaches the app.

use crate::ClaudeHome;
use crate::orchestrator::{self, FEED_MAX, Feed, Mark, Parser, SEQ_STRIDE};
use crate::transcript::{Marked, TranscriptReader, parse_lines, primed, read_range};
use caster_contracts::session::{FeedItem, FeedKind, FeedSession, SessionFeed, SessionInfo};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most items one page or one delta holds.
pub const PAGE_MAX: usize = FEED_MAX;
/// The most bytes one call reads from the file: the gap [`FeedFollower::after`] fills, the window
/// [`FeedFollower::before`] reads back.
pub const READ_MAX: u64 = 64 * 1024 * 1024;
/// The first window an older page reads back from its end; it grows fourfold up to [`READ_MAX`].
const WINDOW: u64 = 1024 * 1024;

/// What [`FeedFollower::after`] answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedDelta {
    /// The items after the asked `seq`; with [`FeedDelta::replaced`], the latest page instead.
    pub feed: SessionFeed,
    /// Drop what is shown and show `feed` in its place: the transcript started a new life (it shrank or was
    /// replaced), the asked `seq` is past its newest item, or the gap since it is over [`READ_MAX`] bytes.
    pub replaced: bool,
}

/// Where a follower finds its transcript.
#[derive(Debug, Clone)]
enum Source {
    /// A transcript file.
    Path(PathBuf),
    /// A session's transcript under the Claude home, looked up again when it moved.
    Session {
        home: ClaudeHome,
        session_id: String,
        known: Option<PathBuf>,
    },
}

/// Follows one session's transcript and serves it as `caster.session.feed/1` pages.
#[derive(Debug)]
pub struct FeedFollower {
    source: Source,
    reader: TranscriptReader,
    /// The header fields that come from the session listing; model, context and busy come from the transcript.
    session: FeedSession,
    /// The reader's restart count when [`FeedFollower::after`] last answered.
    restarts: u64,
    /// The most bytes one call reads from the file ([`READ_MAX`]).
    read_max: u64,
}

impl FeedFollower {
    /// Follows the transcript at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self::new(Source::Path(path.into()))
    }

    /// Follows a session's transcript: the listed one, else `<home>/projects/*/<session_id>.jsonl`. The session's
    /// name, short ID, state and liveness fill the feed's header.
    pub fn for_session(home: ClaudeHome, info: &SessionInfo) -> Self {
        let known = info
            .transcript
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(PathBuf::from);
        let mut f = Self::new(Source::Session {
            home,
            session_id: info.session_id.clone(),
            known,
        });
        f.set_session(info);
        f
    }

    fn new(source: Source) -> Self {
        Self {
            source,
            reader: TranscriptReader::new(),
            session: FeedSession::default(),
            restarts: 0,
            read_max: READ_MAX,
        }
    }

    /// The same follower with another read cap than [`READ_MAX`] (at least 1 byte), so a test reaches the cap with
    /// a small file.
    #[doc(hidden)]
    pub fn with_read_max(mut self, bytes: u64) -> Self {
        self.read_max = bytes.max(1);
        self
    }

    /// Refreshes the header from a newer listing of the session.
    pub fn set_session(&mut self, info: &SessionInfo) {
        self.session.short_id = info.short_id.clone();
        self.session.name = info.name.clone();
        self.session.state = info.state.clone();
        self.session.live = info.live;
        self.session.needs = info.needs.clone();
    }

    /// The newest `limit` items (at most [`PAGE_MAX`]), oldest first; `truncated` when older ones exist.
    pub fn latest(&mut self, limit: usize) -> SessionFeed {
        let limit = limit.clamp(1, PAGE_MAX);
        let Some((_, m)) = self.read() else {
            return self.page(&Feed::default(), Vec::new(), false);
        };
        self.restarts = m.restarts;
        let mut items = items(&m.feed, &m.marks);
        let mut truncated = items.len() > limit;
        items.drain(..items.len().saturating_sub(limit));
        if !truncated && m.older {
            // The reader started mid-file or dropped items: ask the file whether anything older is there.
            let first = items.first().map_or(u64::MAX, |i| i.seq);
            truncated = !self.before(first, 1).items.is_empty();
        }
        self.page(&m.feed, items, truncated)
    }

    /// The items after `seq`, oldest first (at most [`PAGE_MAX`], the newest kept, `truncated` when some were left
    /// out: the caller fills the hole with [`FeedFollower::before`]).
    ///
    /// When the transcript started a new life since the last call (it shrank or was replaced), `seq` is past its
    /// newest item, or more than [`READ_MAX`] bytes were appended since `seq`, the answer is
    /// [`FeedFollower::latest`] with [`PAGE_MAX`] items and [`FeedDelta::replaced`] set. A follower created after
    /// the transcript was replaced cannot tell; the caller drops what it shows when it makes a new follower.
    pub fn after(&mut self, seq: u64) -> FeedDelta {
        let Some((path, m)) = self.read() else {
            return FeedDelta {
                feed: self.page(&Feed::default(), Vec::new(), false),
                replaced: false,
            };
        };
        let mut items = items(&m.feed, &m.marks);
        let restarted = m.restarts != self.restarts;
        self.restarts = m.restarts;
        if restarted || items.last().is_some_and(|l| seq > l.seq) {
            return self.replace();
        }
        let covered = !m.older || items.first().is_some_and(|f| f.seq <= seq);
        if !covered {
            // Too much was appended since `seq` for what the reader keeps: read it from the file.
            let from = line_of(seq).min(m.offset);
            if m.offset - from > self.read_max {
                return self.replace();
            }
            let Ok(bytes) = read_range(&path, from, m.offset) else {
                return self.replace();
            };
            let mut parser = primed(&path, from);
            parse_lines(&mut parser, &bytes, 0, from);
            items = self::items(&parser.feed, &parser.marks);
        }
        items.retain(|i| i.seq > seq);
        let truncated = items.len() > PAGE_MAX;
        items.drain(..items.len().saturating_sub(PAGE_MAX));
        FeedDelta {
            feed: self.page(&m.feed, items, truncated),
            replaced: false,
        }
    }

    /// The latest page, to show in place of what the caller shows.
    fn replace(&mut self) -> FeedDelta {
        FeedDelta {
            feed: self.latest(PAGE_MAX),
            replaced: true,
        }
    }

    /// The `limit` items before `seq` (at most [`PAGE_MAX`]), oldest first; `truncated` when still older ones
    /// exist. Read from the file, so a page reaches past what the reader keeps in memory, but at most
    /// [`READ_MAX`] bytes back from `seq`'s line: a page that stops there is `truncated` when it holds an item (ask
    /// again before its first), and empty and not `truncated` when those bytes hold none.
    ///
    /// When the transcript started a new life that [`FeedFollower::after`] has not reported yet, `seq` belongs to
    /// the old one: the page is empty, and the next `after` replaces the caller's view.
    pub fn before(&mut self, seq: u64, limit: usize) -> SessionFeed {
        let limit = limit.clamp(1, PAGE_MAX);
        let Some((path, m)) = self.read() else {
            return self.page(&Feed::default(), Vec::new(), false);
        };
        if m.restarts != self.restarts {
            return self.page(&m.feed, Vec::new(), false);
        }
        // The page ends with the line `seq` is on: the items before it on that line belong to the page.
        let line = line_of(seq).min(m.offset);
        let stop = line_end(&path, line).unwrap_or(line).min(m.offset);
        let mut window = WINDOW.min(self.read_max);
        loop {
            let start = stop.saturating_sub(window);
            let Ok(bytes) = read_range(&path, start, stop) else {
                return self.page(&m.feed, Vec::new(), false);
            };
            // A window that starts mid-file starts with the end of a line: that line is read by a wider window.
            let begin = if start == 0 {
                Some(0)
            } else {
                bytes.iter().position(|b| *b == b'\n').map(|i| i + 1)
            };
            let mut parser = Parser::default();
            if let Some(begin) = begin {
                parser = primed(&path, start + begin as u64);
                parse_lines(&mut parser, &bytes, begin, start);
            }
            let mut items = items(&parser.feed, &parser.marks);
            items.retain(|i| i.seq < seq);
            let capped = window >= self.read_max;
            if items.len() > limit || start == 0 || capped {
                let truncated = items.len() > limit || (start > 0 && !items.is_empty());
                items.drain(..items.len().saturating_sub(limit));
                return self.page(&m.feed, items, truncated);
            }
            window = window.saturating_mul(4).min(self.read_max);
        }
    }

    /// Reads on through the transcript reader; `None` when there is no transcript.
    fn read(&mut self) -> Option<(PathBuf, Marked)> {
        let path = match &mut self.source {
            Source::Path(p) => p.clone(),
            Source::Session {
                home,
                session_id,
                known,
            } => {
                // A transcript can move (Claude Code relocates sessions); look again if it vanished.
                if known.as_ref().is_none_or(|p| !p.is_file()) {
                    *known = home.transcript(session_id);
                }
                known.clone()?
            }
        };
        if !path.is_file() {
            return None;
        }
        let m = self.reader.read_marked(&path);
        Some((path, m))
    }

    /// A page with the header filled from the session listing and the transcript.
    fn page(&self, feed: &Feed, items: Vec<FeedItem>, truncated: bool) -> SessionFeed {
        let mut session = self.session.clone();
        session.busy = feed.turn_since.is_some();
        session.model = feed.model.clone();
        session.context = (feed.context > 0).then_some(feed.context);
        let mut out = SessionFeed::default();
        out.session = session;
        out.items = items;
        out.recap = Some(feed.recap.clone()).filter(|r| !r.is_empty());
        out.truncated = truncated;
        out
    }
}

/// The contract items of a parsed feed; an item with no number of its own is left out.
fn items(feed: &Feed, marks: &[Mark]) -> Vec<FeedItem> {
    feed.feed
        .iter()
        .zip(marks)
        .filter_map(|(it, mark)| {
            let mut out = FeedItem::default();
            out.seq = mark.seq?;
            out.when = it.when;
            out.kind = kind(it.kind);
            let text = match it.kind {
                orchestrator::FeedKind::Said => mark.markdown.as_deref().unwrap_or(&it.text),
                orchestrator::FeedKind::Tool => it.text.strip_prefix("→ ").unwrap_or(&it.text),
                _ => &it.text,
            };
            out.text = crate::attach::sanitize(text, true);
            Some(out)
        })
        .collect()
}

fn kind(k: orchestrator::FeedKind) -> FeedKind {
    match k {
        orchestrator::FeedKind::You => FeedKind::You,
        orchestrator::FeedKind::Said => FeedKind::Said,
        orchestrator::FeedKind::Tool => FeedKind::Tool,
        orchestrator::FeedKind::Notice => FeedKind::Notice,
        orchestrator::FeedKind::TurnEnd => FeedKind::TurnEnd,
        orchestrator::FeedKind::Error => FeedKind::Error,
    }
}

/// The byte offset of the line an item numbered `seq` comes from.
fn line_of(seq: u64) -> u64 {
    seq.saturating_sub(1) / SEQ_STRIDE
}

/// The byte after the end of the line that starts at `at`; `None` when the line is not whole yet.
fn line_end(p: &Path, at: u64) -> Option<u64> {
    let mut f = std::fs::File::open(p).ok()?;
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut buf = [0u8; 64 * 1024];
    let mut pos = at;
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        if let Some(i) = buf[..n].iter().position(|b| *b == b'\n') {
            return Some(pos + i as u64 + 1);
        }
        pos += n as u64;
    }
}
