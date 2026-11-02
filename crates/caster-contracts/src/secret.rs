//! A secret value: zeroed on drop, never printed, never serialised (architecture §7.7, R-CRED-01).

use zeroize::Zeroizing;

/// A credential or token. It has no `Debug`, `Display` or `Serialize`, so it cannot reach a log, an error
/// message or a file by accident; [`Secret::expose`] is the only way to read it.
///
/// ```compile_fail
/// let s = caster_contracts::secret::Secret::new("value");
/// println!("{:?}", s);
/// ```
///
/// ```compile_fail
/// let s = caster_contracts::secret::Secret::new("value");
/// let _ = serde_json::to_string(&s);
/// ```
#[derive(Clone, Default)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The secret value, for the one call that sends it to its vendor endpoint.
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}
