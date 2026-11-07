//! The structural ID grammar and the known-ID set (architecture §3.2).

use caster_contracts::CasterError;
use caster_contracts::config::IdsSection;
use caster_contracts::ids::SliceId;

/// A compiled ID grammar.
#[derive(Debug, Clone)]
pub struct IdGrammar {
    _compiled: (),
}

impl IdGrammar {
    pub fn from_cfg(_c: &IdsSection) -> Result<Self, CasterError> {
        todo!("F1")
    }

    /// The ID `s` is, when it matches the grammar exactly.
    pub fn parse(&self, _s: &str) -> Option<SliceId> {
        todo!("F1")
    }

    pub fn is_id(&self, _s: &str) -> bool {
        todo!("F1")
    }

    /// Every candidate in `text`. Candidates only: consumers use [`Ids::find_known`].
    pub fn find_all<'a>(&self, _text: &'a str) -> Vec<&'a str> {
        todo!("F1")
    }

    /// A natural sort key: track, numeric step, raw.
    pub fn sort_key(&self, _id: &SliceId) -> (String, u64, String) {
        todo!("F1")
    }

    /// The key a review is stored under.
    pub fn review_key(&self, _id: &SliceId) -> String {
        todo!("F1")
    }

    /// The grammar as a POSIX ERE, for `git log -E --grep`.
    pub fn to_ere(&self) -> String {
        todo!("F1")
    }

    /// Whether `id` matches a glob such as `G2-*`.
    pub fn glob_match(&self, _glob: &str, _id: &SliceId) -> bool {
        todo!("F1")
    }
}

/// Where known IDs come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct KnownSources {
    /// IDs listed in the plan.
    pub plan: Vec<String>,
    /// Brief file names, without extension.
    pub briefs: Vec<String>,
    /// IDs named by commit trailers.
    pub trailers: Vec<String>,
    /// IDs recorded in the ledger.
    pub ledger: Vec<String>,
}

/// The known-ID set. A short ID shared by two slices names neither (the cockpit rule).
#[derive(Debug, Clone, Default)]
pub struct Ids {
    _known: (),
}

impl Ids {
    pub fn from_sources(_g: &IdGrammar, _src: &KnownSources) -> Self {
        todo!("F1")
    }

    /// The known IDs `text` mentions.
    pub fn find_known(&self, _g: &IdGrammar, _text: &str) -> Vec<SliceId> {
        todo!("F1")
    }

    pub fn contains(&self, _id: &str) -> bool {
        todo!("F1")
    }

    /// Pairs of known IDs that differ only by case.
    pub fn case_collisions(&self, _g: &IdGrammar) -> Vec<(String, String)> {
        todo!("F1")
    }
}
