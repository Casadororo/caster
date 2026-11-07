//! Incremental transcript reading: from the byte where the last read stopped, re-reading the tail when the file
//! shrank or was replaced (the cockpit's reader).

use crate::ClaudeHome;
use crate::orchestrator::Feed;

/// A reader that remembers where it stopped in one session's transcript.
#[derive(Debug, Default)]
pub struct TranscriptReader {
    _cursor: Option<(std::path::PathBuf, u64)>,
}

impl TranscriptReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The session's feed, parsing only what was appended since the last call.
    pub fn read(&mut self, _home: &ClaudeHome, _session_id: &str) -> Feed {
        todo!("F5")
    }
}
