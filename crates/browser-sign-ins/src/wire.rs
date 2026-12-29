//! The wire format of `wire/FORMAT.md`: the code a receiver makes, and the
//! package a sender makes for it. The words of the document are not repeated
//! here; the tests check this against its test data.
//!
//! [`Code`] and [`seal`] are the sender's half, [`Offer`] is the receiver's.

mod code;
mod content;
mod offer;
mod package;
#[cfg(test)]
mod tests;

use std::fmt;

use sha2::{Digest, Sha256};

pub(crate) use code::is_host;
pub use code::{Code, CodeError, Purpose, Receiver, Service, Sites};
pub use offer::{Offer, Opened, VALID_FOR};
pub use package::{MAX_PACKAGE, SealError, Sealed, id_at_start, package_id, seal};

/// Four words both sides show, for the person to compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words([&'static str; 4]);

impl Words {
    /// From the code, which holds the receiver's key, and the sender's key.
    fn of(code: &Code, sender_key: &[u8]) -> Self {
        let digest = Sha256::new()
            .chain_update("iii-sign-ins-1 words\0")
            .chain_update(code.text())
            .chain_update(sender_key)
            .finalize();
        let mut first = [0u8; 8];
        first.copy_from_slice(&digest[..8]);
        let bits = u64::from_be_bytes(first);
        Self([53, 42, 31, 20].map(|shift| word((bits >> shift) & 2047)))
    }
}

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join(" "))
    }
}

/// The list has 2048 lines, so every number of 11 bits has a word.
fn word(number: u64) -> &'static str {
    let list = include_str!("../wire/words.txt");
    (0..)
        .zip(list.lines())
        .find_map(|(at, word)| (at == number).then_some(word))
        .unwrap_or_default()
}

/// Why a receiver doesn't take a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooLarge,
    Malformed,
    OtherVersion,
    OtherCode,
    CodeOver,
    NotOpened,
    BadContent,
}

impl Refusal {
    #[cfg(feature = "program")]
    pub(crate) const ALL: [Self; 7] = [
        Self::TooLarge,
        Self::Malformed,
        Self::OtherVersion,
        Self::OtherCode,
        Self::CodeOver,
        Self::NotOpened,
        Self::BadContent,
    ];

    /// Its name in the document, and all a receiver says about it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Malformed => "malformed",
            Self::OtherVersion => "other_version",
            Self::OtherCode => "other_code",
            Self::CodeOver => "code_over",
            Self::NotOpened => "not_opened",
            Self::BadContent => "bad_content",
        }
    }
}

/// Lets a field be left out, but not be `null`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
