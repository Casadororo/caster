//! caster-templates: the embedded `templates/` directory and its rendering with minijinja, strict undefined
//! (architecture §7.15, §16).
//!
//! The signatures are frozen by the bootstrap; slice F7 implements the bodies and the `build.rs` (build plan
//! §1.2).

use caster_contracts::CasterError;
use serde::Serialize;
use serde_json::{Map, Value};

/// The variables a template renders with.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct TemplateCtx(pub Map<String, Value>);

impl TemplateCtx {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a variable, builder style.
    pub fn with(mut self, key: &str, value: Value) -> Self {
        self.0.insert(key.to_string(), value);
        self
    }

    pub fn insert(&mut self, key: &str, value: Value) {
        self.0.insert(key.to_string(), value);
    }
}

/// Renders the template at `name` (a path under `templates/`).
pub fn render(_name: &str, _ctx: &TemplateCtx) -> Result<String, CasterError> {
    todo!("F7")
}

/// The template names under a prefix.
pub fn list(_prefix: &str) -> Vec<&'static str> {
    todo!("F7")
}
