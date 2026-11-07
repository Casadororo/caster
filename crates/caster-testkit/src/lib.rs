//! caster-testkit (dev only): fixture repositories, the canary vendor server, the `fake-exec` bin and
//! `built_bin` (architecture §7.16, §17).
//!
//! The signatures are frozen by the bootstrap; slice F6 implements the bodies (build plan §1.2).

use std::path::{Path, PathBuf};

/// A real git repository with a bare origin, a fixed author and fixed dates, built under
/// `caster_op::fakes::git_test_env`. Its subjects and trailers come from caster-core's default conventions.
#[derive(Debug)]
pub struct FixtureRepo {
    _dir: Option<tempfile::TempDir>,
}

impl FixtureRepo {
    /// An empty repository on `branch`, with a bare origin.
    pub fn new(_branch: &str) -> Self {
        todo!("F6")
    }

    /// The work tree.
    pub fn root(&self) -> &Path {
        todo!("F6")
    }

    /// The bare origin.
    pub fn origin(&self) -> &Path {
        todo!("F6")
    }

    /// Commits a `caster.toml`.
    pub fn config(self, _toml: &str) -> Self {
        todo!("F6")
    }

    /// Commits a brief for `id` with the brief subject and trailers.
    pub fn brief(self, _id: &str) -> Self {
        todo!("F6")
    }

    /// A lane branch for `id` with one lane commit writing `files` (path, content).
    pub fn lane(self, _id: &str, _files: &[(&str, &str)]) -> Self {
        todo!("F6")
    }

    /// Merges `id`'s lane into the integration branch with the merge subject and trailers.
    pub fn merge(self, _id: &str) -> Self {
        todo!("F6")
    }

    /// Pushes the integration branch to the origin.
    pub fn push(self) -> Self {
        todo!("F6")
    }

    /// An arbitrary commit.
    pub fn commit(self, _subject: &str, _trailers: &[(&str, &str)]) -> Self {
        todo!("F6")
    }
}

/// One request the canary server received.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A local HTTP server standing in for a vendor, recording every request, for proving that a token never leaks
/// (used with the `canary-endpoint` features).
#[derive(Debug)]
pub struct CanaryServer {
    _addr: Option<std::net::SocketAddr>,
}

impl CanaryServer {
    /// Answers every request with `status` and `body`.
    pub fn start(_status: u16, _body: &str) -> Self {
        todo!("F6")
    }

    /// Answers every request with a 302 to `location`.
    pub fn redirecting(_location: &str) -> Self {
        todo!("F6")
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        todo!("F6")
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        todo!("F6")
    }
}

/// A workspace binary in the target dir. Panics with "run `cargo build -p <crate> --bins` first" when it is
/// missing: cargo sets `CARGO_BIN_EXE_*` only for the package under test.
pub fn built_bin(_name: &str) -> PathBuf {
    todo!("F6")
}
