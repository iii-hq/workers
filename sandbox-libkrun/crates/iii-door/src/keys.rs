//! Key ids, the compiled release keys and the compiled epoch-min.
//!
//! ```text
//! crates/iii-door/
//!   EPOCH                       one line: the epoch-min, decimal u32 + LF (CODEOWNERS: the iii team)
//!   keys/release-<id>.pub       one per release key: 64 lowercase hex + LF (CODEOWNERS: the iii team)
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

/// The id of the TEST-ONLY key pair of `tests/vectors/` (its private key is
/// in the repository): never trusted. `build.rs` refuses it in `keys/`, the
/// trust file parser refuses it in a `key` line.
pub const TEST_ONLY_KEY_ID: KeyId = KeyId(*b"30e136a4bc5601f4");

/// The release keys compiled from `keys/release-<id>.pub`, sorted by id.
/// The production key is `release-5bcac0bd73997a6d` (epoch 1).
pub const RELEASE_KEYS: &[TrustedKey] = include!(concat!(env!("OUT_DIR"), "/release_keys.rs"));

/// The lowest epoch this door accepts in a signature (from `EPOCH`). Pins
/// have no epoch.
pub const EPOCH_MIN: u32 = include!(concat!(env!("OUT_DIR"), "/epoch_min.rs"));
const _: () = assert!(EPOCH_MIN >= 1, "the first signed release uses epoch 1");

/// The compiled key with this id.
pub fn release_key(id: &KeyId) -> Option<&'static TrustedKey> {
    RELEASE_KEYS.iter().find(|k| k.id == *id)
}

/// The build checks of `EPOCH` and `keys/` (`build.rs` includes the same
/// file), here for their tests.
#[cfg(test)]
#[path = "../build/keyfiles.rs"]
mod keyfiles;

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_ONLY_PUB: &[u8] = include_bytes!("../tests/vectors/test-only-key.pub");

    #[test]
    fn compiled_keys_are_sorted_and_named_by_their_id() {
        assert!(RELEASE_KEYS.windows(2).all(|w| w[0].id < w[1].id));
        for key in RELEASE_KEYS {
            assert_eq!(KeyId::of(&key.public), key.id);
            assert!(release_key(&key.id).is_some());
        }
    }

    #[test]
    fn compiled_keys_are_strict_ed25519_keys_and_never_the_test_key() {
        let test_only = crate::devkey::parse_key_file(TEST_ONLY_PUB).unwrap();
        for key in RELEASE_KEYS {
            assert!(crate::verify::valid_public_key(&key.public), "{}", key.id);
            assert_ne!(key.public, test_only);
        }
        assert_eq!(
            keyfiles::TEST_ONLY_PUBLIC_HEX.as_bytes(),
            TEST_ONLY_PUB.strip_suffix(b"\n").unwrap()
        );
        assert_eq!(KeyId::of(&test_only), TEST_ONLY_KEY_ID);
        assert!(release_key(&TEST_ONLY_KEY_ID).is_none());
    }

    #[test]
    fn ids_are_16_lowercase_hex() {
        assert!(KeyId::parse(b"30e136a4bc5601f4").is_some());
        for bad in [
            &b"30E136A4BC5601F4"[..],
            b"30e136a4bc5601f",
            b"30e136a4bc5601f40",
            b"30e136a4bc5601g4",
            b"30e136a4bc5601f\n",
            b" 30e136a4bc5601f",
            b"",
        ] {
            assert!(KeyId::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_id_is_the_first_8_bytes_of_sha256_in_lowercase_hex() {
        let public = crate::devkey::parse_key_file(TEST_ONLY_PUB).unwrap();
        let id = KeyId::of(&public);
        assert_eq!(id.as_str(), "30e136a4bc5601f4");
        assert_eq!(id.to_string(), "30e136a4bc5601f4");
        assert_eq!(KeyId::parse(id.as_str().as_bytes()), Some(id));
        let digest = Sha256::digest(public);
        assert_eq!(id.as_str(), crate::hex::encode_lower(&digest[..8]));
        assert_ne!(KeyId::of(&[0; 32]), KeyId::of(&[1; 32]));
    }

    #[test]
    fn epoch_file_is_one_canonical_decimal_at_least_1() {
        assert_eq!(keyfiles::parse_epoch_file(b"1\n"), Ok(1));
        assert_eq!(keyfiles::parse_epoch_file(b"42\n"), Ok(42));
        assert_eq!(keyfiles::parse_epoch_file(b"4294967295\n"), Ok(u32::MAX));
        for bad in [
            &b"0\n"[..],
            b"1",
            b"01\n",
            b"+1\n",
            b"-1\n",
            b" 1\n",
            b"1 \n",
            b"1\r\n",
            b"1\n\n",
            b"\n",
            b"",
            b"4294967296\n",
            b"99999999999\n",
            b"0x1\n",
            b"1e3\n",
        ] {
            assert!(keyfiles::parse_epoch_file(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn key_folder_accepts_only_reviewed_key_files() {
        // A key that is not the test-only key, with its true id (hex and
        // id with letters, so that the uppercase cases differ).
        let public = [0xab; 32];
        let hex = crate::hex::encode_lower(&public);
        let id = KeyId::of(&public).to_string();
        let name = format!("release-{id}.pub");
        let content = format!("{hex}\n");
        assert_eq!(
            keyfiles::check_key_entry(&name, true, content.as_bytes()),
            Ok(Some((id.clone(), public)))
        );
        assert_eq!(keyfiles::check_key_entry(".gitkeep", true, b""), Ok(None));

        let other_id = KeyId::of(&[8u8; 32]).to_string();
        let refused: Vec<(String, bool, String)> = vec![
            (name.clone(), false, content.clone()), // symlink or folder
            (".gitkeep".into(), false, String::new()),
            (format!("release-{other_id}.pub"), true, content.clone()), // id of another key
            (
                format!("release-{}.pub", id.to_uppercase()),
                true,
                content.clone(),
            ),
            (format!("release-{}.pub", &id[..15]), true, content.clone()),
            (format!("release-{id}.pub.bak"), true, content.clone()),
            (format!("release-{id}.PUB"), true, content.clone()),
            (format!("test-{id}.pub"), true, content.clone()),
            (format!("{id}.pub"), true, content.clone()),
            ("README".into(), true, String::new()),
            (".DS_Store".into(), true, String::new()),
            (name.clone(), true, hex.clone()),          // no LF
            (name.clone(), true, format!("{hex}\n\n")), // extra line
            (name.clone(), true, format!("{hex}\r\n")), // CRLF
            (name.clone(), true, format!("{}\n", hex.to_uppercase())),
            (name.clone(), true, format!("{}\n", &hex[..62])),
            (name.clone(), true, format!("{hex}00\n")),
            (name.clone(), true, format!(" {hex}\n")),
            (name.clone(), true, String::new()),
        ];
        for (name, regular, content) in refused {
            assert!(
                keyfiles::check_key_entry(&name, regular, content.as_bytes()).is_err(),
                "{name} {regular} {content:?}"
            );
        }

        // The test-only key, even under its true id.
        let test_only = TEST_ONLY_PUB;
        let test_id = "30e136a4bc5601f4";
        assert!(
            keyfiles::check_key_entry(&format!("release-{test_id}.pub"), true, test_only)
                .unwrap_err()
                .contains("test-only")
        );
    }

    #[test]
    fn release_keys_code_is_sorted_rust() {
        let a = ([1u8; 32], KeyId::of(&[1u8; 32]).to_string());
        let b = ([2u8; 32], KeyId::of(&[2u8; 32]).to_string());
        let code = keyfiles::release_keys_code(vec![(b.1.clone(), b.0), (a.1.clone(), a.0)]);
        let (first, second) = if a.1 < b.1 {
            (&a.1, &b.1)
        } else {
            (&b.1, &a.1)
        };
        assert!(code.find(first.as_str()).unwrap() < code.find(second.as_str()).unwrap());
        assert!(code.starts_with("&[\n") && code.ends_with(']'));
        assert_eq!(keyfiles::release_keys_code(Vec::new()), "&[\n]");
    }
}
