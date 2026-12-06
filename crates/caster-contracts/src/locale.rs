//! The owner's locale: question markers and owner words (architecture §6.6, §10.4).
//!
//! The type lives here so that caster-formats (questions) and caster-core (presets, owner-act matching) share
//! it without depending on each other; the presets (`en`, `pt-BR`, `legacy`) are caster-core's.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Question markers and owner words of one language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Locale {
    /// The locale tag, for example `en` or `pt-BR`.
    pub tag: String,
    pub answer: String,
    pub default: String,
    pub question: String,
    pub context: String,
    pub options: String,
    pub blocks: String,
    pub source: String,
    /// Words that lift a hold.
    pub go: Vec<String>,
    /// Words that start a hold.
    pub hold: Vec<String>,
    /// Words that sign off a gate.
    pub signoff: Vec<String>,
    /// Words that mark a recommended option.
    pub recommend: Vec<String>,
    /// Words that withdraw a request in a prompt: `<word> R12` (specialists §5.1).
    pub cancel: Vec<String>,
    /// Words that address the whole team in a prompt, which the Head answers as it answers `head`: `<word>, <text>`
    /// (specialists §5.1).
    pub team: Vec<String>,
    /// Words that accept a slice's candidate goldens in a prompt: `<word> <ID> <sha8>` (specialists §6.5).
    pub accept: Vec<String>,
    /// Words that make the `machine` act in a prompt, typed alone: the proof jobs that wait for the machine run now
    /// (specialists §8).
    pub machine: Vec<String>,
}
