use std::fmt;

use zeroize::Zeroizing;

/// Text nobody may see by accident: a cookie's name or value, or a key.
///
/// `Debug` prints a fixed word, there is no `Display`, no `Clone` and no
/// serialization, and the memory is wiped on drop. `Zeroizing` alone would
/// print what it holds.
pub struct Secret(Zeroizing<String>);

impl Secret {
    #[must_use]
    pub fn new(text: String) -> Self {
        Self(Zeroizing::new(text))
    }

    /// The text itself. For decrypting and for sending, never for a message.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[hidden]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_shows_nothing_of_the_text() {
        let secret = Secret::new("made-up-value".to_string());
        assert_eq!(format!("{secret:?}"), "[hidden]");
        assert_eq!(format!("{secret:#?}"), "[hidden]");
    }
}
