//! caster-core: config load, scope and trust, the ID grammar, conventions, locale, economy and owner derivation
//! (architecture §7.3).
//!
//! - [`config`]: discovery of `caster.toml`, the trusted config of the main root, the user config, scope checks,
//!   validation, presets and the `explain` key table (architecture §4).
//! - [`ids`]: the structural ID grammar, compiled to a Rust regex and a POSIX ERE that agree, and the known-ID set
//!   (§3.2).
//! - [`conventions`]: commit subjects, trailers and lane branch kinds (§3.4).
//! - [`locale`]: the `en`, `pt-BR` and `legacy` presets (§6.6).
//! - [`economy`]: `cost_eq`, calibration, the budget verdict and the pace functions (§13).
//! - [`owner`]: hold and sign-off state from the ledger, and owner-act recognition in prompts (§10.5).
//! - [`proof`]: the exam lint of a specialist's `proof/exam.toml` against the trusted config
//!   (docs/design/specialists.md §3.3).
//!
//! The public signatures are frozen by the bootstrap (build plan §1.2). Nothing here reads the process
//! environment; the one process this crate spawns is `git`, under `LC_ALL=C`.

pub mod config;
pub mod conventions;
pub mod economy;
pub mod ids;
pub mod locale;
pub mod owner;
pub mod proof;
