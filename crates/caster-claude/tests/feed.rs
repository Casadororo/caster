//! The session feed `caster.session.feed/1` from a transcript (app.md §2.4, §7 D4): stable numbers, deltas after a
//! number, older pages before one, against the generic fixture `fixtures/transcripts/orchestrator.jsonl`.

use caster_claude::ClaudeHome;
use caster_claude::feed::FeedFollower;
use caster_claude::transcript::TranscriptReader;
use caster_contracts::schema;
use caster_contracts::session::{FeedItem, FeedKind, SESSION_FEED_CONTRACT, SessionFeed, SessionInfo};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/orchestrator.jsonl")
}

/// A copy of the fixture in a temp folder, so a test can append to it.
fn copy() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orchestrator.jsonl");
    std::fs::copy(fixture(), &path).unwrap();
    (dir, path)
}

fn seqs(items: &[FeedItem]) -> Vec<u64> {
    items.iter().map(|i| i.seq).collect()
}

fn append(path: &Path, text: &str) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn line(when: &str, kind: &str, text: &str) -> String {
    match kind {
        "user" => format!(r#"{{"type":"user","timestamp":"{when}","message":{{"role":"user","content":"{text}"}}}}"#),
        _ => format!(
            r#"{{"type":"assistant","timestamp":"{when}","message":{{"model":"claude-opus-5-5","content":[{{"type":"text","text":"{text}"}}]}}}}"#
        ),
    }
}

#[test]
fn feed_follower_pages_and_deltas() {
    let (_dir, path) = copy();

    // The fixture through the transcript reader, then as the contract.
    let parsed = TranscriptReader::new().read_path(&path);
    let mut f = FeedFollower::at(&path);
    let feed = f.latest(300);
    assert_eq!(feed.items.len(), parsed.feed.len(), "one contract item per feed item");
    let kinds: Vec<FeedKind> = feed.items.iter().map(|i| i.kind).collect();
    use FeedKind::*;
    assert_eq!(
        kinds,
        [
            You, Said, Tool, Said, TurnEnd, You, Tool, Said, Tool, Tool, Said, Tool, TurnEnd, Notice, Said, TurnEnd,
            You, Error
        ],
        "meta lines, thinking and tool results drop out"
    );
    let items = &feed.items;
    assert_eq!(items[0].text, "Where does acme-api stand? Keep it short.");
    assert!(
        items[3]
            .text
            .starts_with("**acme-api** is in the build stage.\n\n- `G1-S3` merged"),
        "the model's Markdown is kept: {:?}",
        items[3].text
    );
    assert_eq!(
        items[2].text, "Bash: Read the project status",
        "a tool call is a one-line description"
    );
    assert_eq!(items[6].text, "Read: docs/process/reviews/G1-S4.md");
    assert_eq!(items[4].text, "26s");
    assert_eq!(items[12].text, "2m");
    assert_eq!(items[13].text, "Lane G2-S1 reported: accepted yes");
    assert_eq!(items[17].text, "Usage limit reached; resets 16:00");
    assert!(items[0].when.is_some());
    assert!(
        seqs(items).windows(2).all(|w| w[0] < w[1]),
        "numbers grow with the place in the file"
    );
    assert!(items[0].seq > 0, "no item is numbered 0");
    assert_eq!(
        items[2].seq,
        items[1].seq + 1,
        "two items of one line take consecutive numbers"
    );
    assert!(!feed.truncated, "the whole transcript fits");
    assert!(feed.session.busy, "the last prompt has no turn end yet");
    assert_eq!(
        feed.session.model, "claude-opus-5-5",
        "the synthetic error keeps the real model"
    );
    assert_eq!(feed.session.context, Some(51_504));
    assert_eq!(
        feed.recap.as_deref(),
        Some("The goal is to finish wave G2 of acme-api. G1-S4 is merged and G2-S1 waits for review.")
    );

    // A re-read, and a fresh follower, number every item the same.
    assert_eq!(f.latest(300), feed);
    let again = FeedFollower::at(&path).latest(300);
    assert_eq!(seqs(&again.items), seqs(items), "seq is stable across a re-read");
    let newest = f.latest(5);
    assert_eq!(seqs(&newest.items), seqs(&items[13..]));
    assert!(newest.truncated, "older items exist before the newest five");

    // Older pages, read from the file.
    let page = f.before(items[10].seq, 4);
    assert_eq!(seqs(&page.items), seqs(&items[6..10]));
    assert_eq!(page.items, items[6..10].to_vec(), "a page carries the same items");
    assert!(page.truncated);
    let first = f.before(items[2].seq, 10);
    assert_eq!(
        seqs(&first.items),
        seqs(&items[..2]),
        "items before it on its own line belong to the page"
    );
    assert!(!first.truncated);
    assert!(f.before(items[0].seq, 10).items.is_empty());

    // Deltas: nothing new, then what was appended, with every older number unchanged.
    let last = items.last().unwrap().seq;
    let none = f.after(last);
    assert!(none.feed.items.is_empty() && !none.replaced);
    append(
        &path,
        &format!(
            "{}\n{}\n",
            line("2026-11-15T16:05:00Z", "user", "Go on with the review."),
            line("2026-11-15T16:05:09Z", "assistant", "Reviewing **G2-S1** now.")
        ),
    );
    let delta = f.after(last);
    assert!(!delta.replaced);
    let delta = delta.feed;
    assert_eq!(
        delta.items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
        ["Go on with the review.", "Reviewing **G2-S1** now."]
    );
    assert!(delta.items.iter().all(|i| i.seq > last));
    assert!(!delta.truncated);
    let grown = FeedFollower::at(&path).latest(300);
    assert_eq!(
        seqs(&grown.items[..items.len()]),
        seqs(items),
        "appending renumbers nothing"
    );
    assert_eq!(
        seqs(&f.after(items[15].seq).feed.items),
        seqs(&grown.items[16..]),
        "a delta from an older number"
    );

    // A line still being written waits for its end.
    let partial = line("2026-11-15T16:06:00Z", "user", "One more thing.");
    let (a, b) = partial.split_at(30);
    append(&path, a);
    let newest = grown.items.last().unwrap().seq;
    assert!(f.after(newest).feed.items.is_empty());
    append(&path, &format!("{b}\n"));
    let done = f.after(newest).feed;
    assert_eq!(done.items.len(), 1);
    assert_eq!(done.items[0].text, "One more thing.");

    // A transcript rewritten shorter starts a new life: the delta is the latest page, marked to replace the view.
    std::fs::write(
        &path,
        format!("{}\n", line("2026-11-15T17:00:00Z", "user", "Fresh start.")),
    )
    .unwrap();
    let older = f.before(done.items[0].seq, 10);
    assert!(
        older.items.is_empty() && !older.truncated,
        "a number of the old life has no older page"
    );
    let fresh = f.after(done.items[0].seq);
    assert!(fresh.replaced, "a new life replaces what the caller shows");
    assert_eq!(fresh.feed.items.len(), 1);
    assert_eq!(fresh.feed.items[0].text, "Fresh start.");
    let fresh_seq = fresh.feed.items[0].seq;
    assert!(
        !f.after(fresh_seq).replaced,
        "the new life's own numbers are deltas again"
    );

    // Replaced by a transcript larger than the old one: its numbers pass the asked one, and the reply still says
    // to replace.
    let mut bigger = std::fs::read_to_string(fixture()).unwrap();
    for i in 0..40 {
        bigger.push_str(&line(
            "2026-11-15T18:00:00Z",
            "assistant",
            &format!("Line {i} of a longer life."),
        ));
        bigger.push('\n');
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, &bigger).unwrap();
    new_life(&path);
    let replaced = f.after(fresh_seq);
    assert!(replaced.replaced, "a larger replacement is still a new life");
    assert!(
        replaced.feed.items[0].seq > fresh_seq,
        "its numbers alone could not tell the caller"
    );
    assert_eq!(replaced.feed.items.last().unwrap().text, "Line 39 of a longer life.");
}

/// Gives the file a creation time of its own, as a transcript written anew has. Windows hands a file created under
/// a name just freed the old file's creation time (tunneling), so the test sets one.
fn new_life(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_times(std::fs::FileTimes::new().set_created(when)).unwrap();
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[test]
fn feed_seq_survives_a_mid_file_start() {
    // Over 16 MiB of tool results first, so the reader starts mid-file; the fixture follows.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.jsonl");
    let filler = format!(
        "{}\n",
        r#"{"type":"user","timestamp":"2026-11-15T13:00:00Z","message":{"role":"user","content":[{"tool_use_id":"t","type":"tool_result","content":"PAD"}]}}"#
            .replace("PAD", &"x".repeat(1000))
    );
    let mut text = filler.repeat(17 * 1024);
    text.push_str(&std::fs::read_to_string(fixture()).unwrap());
    std::fs::write(&path, &text).unwrap();

    let mut f = FeedFollower::at(&path);
    let latest = f.latest(300);
    assert_eq!(latest.items.len(), 18);
    assert!(
        !latest.truncated,
        "nothing older than the fixture's items, though the read started mid-file"
    );
    let scanned = f.before(u64::MAX, 300);
    assert_eq!(
        scanned.items, latest.items,
        "a read from the file numbers them as the reader did"
    );
    let base = (filler.len() * 17 * 1024) as u64;
    assert!(
        latest.items[0].seq > base * 1024,
        "numbered from the line's byte offset"
    );
}

#[test]
fn feed_follower_finds_a_session_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(fixture(), dir.join("0a1b2c3d.jsonl")).unwrap();
    let mut info = SessionInfo::default();
    info.session_id = "0a1b2c3d".into();
    info.short_id = "a3f9c2".into();
    info.name = "main".into();
    info.state = "running".into();
    info.live = true;
    let mut f = FeedFollower::for_session(ClaudeHome::at(tmp.path()), &info);
    let feed = f.latest(3);
    assert_eq!(feed.session.short_id, "a3f9c2");
    assert_eq!(feed.session.name, "main");
    assert!(feed.session.live);
    assert_eq!(feed.items.len(), 3);
    assert!(feed.truncated);

    info.session_id = "ffffffff".into();
    let mut none = FeedFollower::for_session(ClaudeHome::at(tmp.path()), &info);
    let empty = none.latest(10);
    assert!(empty.items.is_empty() && !empty.truncated);
    assert_eq!(empty.session.short_id, "a3f9c2", "the header still names the session");
}

#[test]
fn session_feed_contract_roundtrip() {
    let feed: SessionFeed = FeedFollower::at(fixture()).latest(300);
    let json = serde_json::to_value(&feed).unwrap();
    let back: SessionFeed = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(back, feed);

    // The JSON has exactly the fields the served schema requires, and each kind is one the schema names.
    let schema = schema::schema(SESSION_FEED_CONTRACT).expect("the catalog serves the feed contract");
    let s = schema.as_value();
    let required = |v: &Value| -> Vec<String> {
        let mut r: Vec<String> = v["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        r.sort();
        r
    };
    let keys = |v: &Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&json), required(s));
    assert_eq!(keys(&json["session"]), required(&s["$defs"]["FeedSession"]));
    let kinds: Vec<&str> = s["$defs"]["FeedKind"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|k| k["const"].as_str())
        .collect();
    let items = json["items"].as_array().unwrap();
    assert_eq!(items.len(), 18);
    for item in items {
        assert_eq!(keys(item), required(&s["$defs"]["FeedItem"]));
        assert!(item["seq"].is_u64());
        assert!(kinds.contains(&item["kind"].as_str().unwrap()), "{item}");
    }
    let mut seen: Vec<&str> = items.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    seen.sort();
    seen.dedup();
    assert_eq!(
        seen,
        ["error", "notice", "said", "tool", "turn_end", "you"],
        "the fixture has every kind"
    );
}

/// A tool-result line of about `size` bytes: it shows nothing, so it pads a transcript.
fn filler(when: &str, size: usize) -> String {
    format!(
        r#"{{"type":"user","timestamp":"{when}","message":{{"role":"user","content":[{{"tool_use_id":"t","type":"tool_result","content":"{}"}}]}}}}"#,
        "x".repeat(size)
    ) + "\n"
}

/// A task notification line.
fn notice(when: &str, id: &str, summary: &str) -> String {
    format!(
        r#"{{"type":"user","timestamp":"{when}","message":{{"role":"user","content":"<task-notification><task-id>{id}</task-id><status>completed</status><summary>{summary}</summary></task-notification>"}}}}"#
    ) + "\n"
}

fn texts(items: &[FeedItem]) -> Vec<&str> {
    items.iter().map(|i| i.text.as_str()).collect()
}

#[test]
fn feed_gap_and_truncation_past_the_reader_window() {
    // Two items, 17 MiB of tool results, then the fixture: the reader starts mid-file, after the first two.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.jsonl");
    let mut text = format!(
        "{}\n{}\n",
        line("2026-11-15T12:00:00Z", "user", "An early question."),
        line("2026-11-15T12:00:05Z", "assistant", "An early answer.")
    );
    text.push_str(&filler("2026-11-15T12:30:00Z", 1000).repeat(17 * 1024));
    text.push_str(&std::fs::read_to_string(fixture()).unwrap());
    std::fs::write(&path, &text).unwrap();

    let mut f = FeedFollower::at(&path);
    let latest = f.latest(300);
    assert_eq!(latest.items.len(), 18, "the reader holds the fixture only");
    assert!(latest.truncated, "older items exist before where the reader started");
    let early = f.before(latest.items[0].seq, 10);
    assert_eq!(texts(&early.items), ["An early question.", "An early answer."]);
    assert!(!early.truncated);

    // A small delta, then more than the reader keeps: the gap is read from the file.
    let old_last = latest.items.last().unwrap().seq;
    append(&path, &format!("{}\n", line("2026-11-15T16:10:00Z", "user", "Next.")));
    let small = f.after(old_last);
    assert!(!small.replaced && !small.feed.truncated);
    assert_eq!(texts(&small.feed.items), ["Next."]);
    let next = small.feed.items[0].seq;
    let mut many = String::new();
    for i in 0..420 {
        many.push_str(&line("2026-11-15T16:11:00Z", "assistant", &format!("Step {i}.")));
        many.push('\n');
    }
    append(&path, &many);
    let gap = f.after(next);
    assert!(!gap.replaced);
    assert_eq!(gap.feed.items.len(), 400, "a delta holds at most a page");
    assert!(gap.feed.truncated, "the oldest 20 were left out");
    assert_eq!(gap.feed.items[0].text, "Step 20.");
    assert_eq!(gap.feed.items.last().unwrap().text, "Step 419.");
    assert!(gap.feed.items.iter().all(|i| i.seq > next));
    let fresh = FeedFollower::at(&path).latest(400);
    assert_eq!(
        gap.feed.items, fresh.items,
        "the gap read numbers items as a fresh reader does"
    );
    let hole = f.before(gap.feed.items[0].seq, 400);
    assert_eq!(
        hole.items.len(),
        41,
        "back to the file's start: 2 early, 18 fixture, Next and 20 steps"
    );
    assert!(!hole.truncated);
    assert_eq!(
        texts(&hole.items[hole.items.len() - 21..]),
        std::iter::once("Next.".to_string())
            .chain((0..20).map(|i| format!("Step {i}.")))
            .collect::<Vec<_>>(),
        "the caller fills the hole with an older page"
    );

    // Past the read cap the gap is not read: the latest page replaces the view, and an older page stops at the
    // cap.
    let mut capped = FeedFollower::at(&path).with_read_max(2 * 1024 * 1024);
    let top = capped.latest(400);
    let jump = capped.after(early.items[1].seq);
    assert!(jump.replaced, "a gap over the cap replaces the view");
    assert_eq!(jump.feed.items, top.items);
    let back = capped.before(top.items[0].seq, 400);
    assert_eq!(back.items.len(), 39, "20 steps, Next and the fixture, within the cap");
    assert!(
        back.truncated,
        "the page stopped at the cap with bytes unread before it"
    );
    let beyond = capped.before(back.items[0].seq, 10);
    assert!(
        beyond.items.is_empty() && !beyond.truncated,
        "items more than the cap of padding back are not served"
    );
}

#[test]
fn feed_repeats_show_once_wherever_a_read_starts() {
    // A notification delivered twice, 3 minutes apart, with over a megabyte of tool results between the copies.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("repeat.jsonl");
    let mut text = line("2026-11-15T10:00:00Z", "user", "Start the lane.") + "\n";
    text.push_str(&notice("2026-11-15T10:01:00Z", "b7", "Lane G3 reported"));
    text.push_str(&filler("2026-11-15T10:02:00Z", 1000).repeat(1536));
    text.push_str(&(line("2026-11-15T10:03:00Z", "assistant", "Reading the report.") + "\n"));
    text.push_str(&notice("2026-11-15T10:04:00Z", "b7", "Lane G3 reported"));
    text.push_str(&(line("2026-11-15T10:05:00Z", "assistant", "Merged.") + "\n"));
    text.push_str(&(line("2026-11-15T10:06:00Z", "assistant", "Done.") + "\n"));
    std::fs::write(&path, &text).unwrap();

    let mut f = FeedFollower::at(&path);
    let all = f.latest(300);
    assert_eq!(
        texts(&all.items),
        [
            "Start the lane.",
            "Lane G3 reported",
            "Reading the report.",
            "Merged.",
            "Done."
        ],
        "the second copy is a repeat"
    );
    // An older page whose window starts between the copies drops the repeat too.
    let done = all.items[4].seq;
    let page = f.before(done, 2);
    assert_eq!(page.items, all.items[2..4].to_vec());
    assert!(page.truncated);
    // So does a gap read that starts after the first copy: the reader dropped the asked item, so the delta is read
    // from the file, from the line between the copies.
    let small = dir.path().join("repeat-gap.jsonl");
    let mut text = notice("2026-11-15T11:01:00Z", "d4", "Lane G5 reported");
    text.push_str(&(line("2026-11-15T11:02:00Z", "assistant", "Reading G5.") + "\n"));
    std::fs::write(&small, &text).unwrap();
    let mut g = FeedFollower::at(&small);
    let reading = g.latest(10).items[1].seq;
    let mut more = notice("2026-11-15T11:04:00Z", "d4", "Lane G5 reported");
    for i in 0..400 {
        more.push_str(&(line("2026-11-15T11:05:00Z", "assistant", &format!("Step {i}.")) + "\n"));
    }
    append(&small, &more);
    let gap = g.after(reading);
    assert!(!gap.replaced);
    assert_eq!(gap.feed.items.len(), 400);
    assert!(!gap.feed.truncated, "the repeat is not an item, so the 400 steps fit");
    assert_eq!(gap.feed.items[0].text, "Step 0.");

    // A reader that starts mid-file, after the first copy, drops the second.
    let big = dir.path().join("repeat-big.jsonl");
    let mut text = notice("2026-11-15T10:01:00Z", "c9", "Lane G4 reported");
    text.push_str(&filler("2026-11-15T10:02:00Z", 1000).repeat(16 * 1024 + 512));
    text.push_str(&notice("2026-11-15T10:04:00Z", "c9", "Lane G4 reported"));
    text.push_str(&(line("2026-11-15T10:05:00Z", "assistant", "Merged G4.") + "\n"));
    std::fs::write(&big, &text).unwrap();
    let mut b = FeedFollower::at(&big);
    let tail = b.latest(300);
    assert_eq!(
        texts(&tail.items),
        ["Merged G4."],
        "the repeat stays out though its first copy was not read"
    );
    assert!(tail.truncated);
    let first = b.before(tail.items[0].seq, 10);
    assert_eq!(texts(&first.items), ["Lane G4 reported"]);
}

#[test]
fn feed_text_carries_no_control_characters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hostile.jsonl");
    let text = [
        line("2026-11-15T10:00:00Z", "user", r"Look\u001b[2J here\u0007"),
        line(
            "2026-11-15T10:00:05Z",
            "assistant",
            r"**Bold**\u001b]0;title\u0007 and \u202eevil\r\nnext",
        ),
    ]
    .join("\n")
        + "\n";
    std::fs::write(&path, text).unwrap();
    let feed = FeedFollower::at(&path).latest(10);
    assert_eq!(texts(&feed.items), ["Look[2J here", "**Bold**]0;title and evil\nnext"]);
    for item in &feed.items {
        assert!(
            item.text.chars().all(|c| !c.is_control() || c == '\t' || c == '\n'),
            "{:?}",
            item.text
        );
    }
}
