//! A token, code, verifier, cookie or key in memory.
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Serializes as the plain string, for the vault and for the one answer that carries an access token. `Debug` never
/// prints it, and there is no `Display`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Compares digests, so the time it takes says nothing of how much of `other` was right.
    pub fn is(&self, other: &str) -> bool {
        Sha256::digest(self.0.as_bytes()) == Sha256::digest(other.as_bytes())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_it() {
        let secret = Secret::new("very-secret");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(
            serde_json::to_string(&secret).unwrap(),
            "\"very-secret\"",
            "the vault gets the value"
        );
    }

    #[test]
    fn it_equals_itself_only() {
        let secret = Secret::new("abc");
        assert!(secret.is("abc"));
        for other in ["", "ab", "abcd", "ABC"] {
            assert!(!secret.is(other), "{other}");
        }
    }
}
