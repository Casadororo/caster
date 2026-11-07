//! Commit subjects, trailers and lane branch kinds (architecture §3.4).

use crate::ids::IdGrammar;
use caster_contracts::CasterError;
use caster_contracts::config::{CommitsSection, LaneKind};
use caster_contracts::ids::SliceId;

/// What a commit is, by its trailers and subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitKind {
    Brief {
        ids: Vec<SliceId>,
    },
    Lane {
        id: SliceId,
    },
    Merge {
        id: SliceId,
        executor: Option<String>,
        source: Option<String>,
    },
    Plan {
        ids: Vec<SliceId>,
    },
    Owner,
    Docs,
    Other,
}

/// The compiled commit templates.
#[derive(Debug, Clone)]
pub struct Conventions {
    _compiled: (),
}

impl Conventions {
    pub fn from_cfg(_c: &CommitsSection, _g: &IdGrammar) -> Result<Self, CasterError> {
        todo!("F1")
    }

    /// Trailers first, then the subject templates.
    pub fn classify(&self, _subject: &str, _trailers: &[(String, String)]) -> CommitKind {
        todo!("F1")
    }

    pub fn subject(&self, _kind: &CommitKind, _summary: &str, _sha7: Option<&str>) -> String {
        todo!("F1")
    }

    pub fn trailers(&self, _kind: &CommitKind) -> Vec<(String, String)> {
        todo!("F1")
    }

    /// The lane kind of a branch, by `git.lane_branches`.
    pub fn lane_kind(&self, _branch: &str) -> Option<LaneKind> {
        todo!("F1")
    }
}
