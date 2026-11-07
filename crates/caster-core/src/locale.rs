//! Locale presets: `en`, `pt-BR` and `legacy` (architecture §6.6, §10.4). The type lives in caster-contracts.

use caster_contracts::config::ProjectConfig;
pub use caster_contracts::locale::Locale;

/// A preset by tag; an unknown tag gives `en`.
pub fn preset(_tag: &str) -> Locale {
    todo!("F1")
}

/// The project's locale: its `owner_language` preset, with `[questions]` overrides for `custom`.
pub fn resolve(_p: &ProjectConfig) -> Locale {
    todo!("F1")
}
