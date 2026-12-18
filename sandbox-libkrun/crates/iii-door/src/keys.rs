//! Key ids, the compiled release keys and the compiled epoch-min.
//!
//! ```text
//! crates/iii-door/
//!   EPOCH                       one line: the epoch-min, decimal u32 + LF (CODEOWNERS: owner)
//!   keys/release-<id>.pub       one per release key: 64 lowercase hex + LF (CODEOWNERS: owner)
//!   keys/.gitkeep               the only other file allowed in keys/
//! build.rs ── checks every file, id == key_id(public) ──> OUT_DIR/release_keys.rs, epoch_min.rs
//! ```
//!
//! Any other file in `keys/`, a bad name or a bad content fails the build:
//! only reviewed key files are compiled (review L4). Test keys never go in
//! `keys/` (see `tests/vectors/`).

use sha2::{Digest, Sha256};

/// Length of a key id: the first 16 hex digits (8 bytes) of
/// `sha256(public key)`, over the 32 raw public key bytes.
pub const KEY_ID_LEN: usize = 16;

/// A key id: 16 lowercase hex ASCII bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyId(pub(crate) [u8; KEY_ID_LEN]);

impl KeyId {
    /// The id of an Ed25519 public key.
    pub fn of(public: &[u8; 32]) -> KeyId {
        let digest = Sha256::digest(public);
        let hex = crate::hex::encode_lower(&digest[..KEY_ID_LEN / 2]);
        let mut id = [0u8; KEY_ID_LEN];
        id.copy_from_slice(hex.as_bytes());
        KeyId(id)
    }

    /// Exactly 16 lowercase hex digits.
    pub fn parse(text: &[u8]) -> Option<KeyId> {
        (text.len() == KEY_ID_LEN && crate::hex::is_lower_hex(text)).then(|| {
            let mut id = [0u8; KEY_ID_LEN];
            id.copy_from_slice(text);
            KeyId(id)
        })
    }

    pub fn as_str(&self) -> &str {
        // Only lowercase hex is ever stored.
        std::str::from_utf8(&self.0).expect("ascii hex")
    }
}

impl std::fmt::Display for KeyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A public key the door trusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedKey {
    pub id: KeyId,
    pub public: [u8; 32],
}

/// The release keys compiled from `keys/release-<id>.pub`, sorted by id.
/// Empty until the owner commits the production public key.
pub const RELEASE_KEYS: &[TrustedKey] = include!(concat!(env!("OUT_DIR"), "/release_keys.rs"));

/// The lowest epoch this door accepts in a signature (from `EPOCH`). Pins
/// have no epoch.
pub const EPOCH_MIN: u32 = include!(concat!(env!("OUT_DIR"), "/epoch_min.rs"));
const _: () = assert!(EPOCH_MIN >= 1, "the first signed release uses epoch 1");

/// The compiled key with this id.
pub fn release_key(id: &KeyId) -> Option<&'static TrustedKey> {
    RELEASE_KEYS.iter().find(|k| k.id == *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_keys_are_sorted_and_named_by_their_id() {
        assert!(RELEASE_KEYS.windows(2).all(|w| w[0].id < w[1].id));
        for key in RELEASE_KEYS {
            assert_eq!(KeyId::of(&key.public), key.id);
        }
    }

    #[test]
    fn ids_are_16_lowercase_hex() {
        assert!(KeyId::parse(b"30e136a4bc5601f4").is_some());
        assert!(KeyId::parse(b"30E136A4BC5601F4").is_none());
        assert!(KeyId::parse(b"30e136a4bc5601f").is_none());
    }
}
