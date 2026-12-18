//! The trust file [`crate::paths::TRUST_FILE`] (design sections 3, 12):
//! extra keys (CI and dev keys) and hash pins. Release keys are compiled in
//! and never appear here.
//!
//! ```text
//! # comment                                   any line whose first byte is '#'
//!                                             an empty line
//! key <16 lowercase hex id> <64 lowercase hex Ed25519 public key>
//! pin <vmm|jail> <64 lowercase hex sha256 of the payload>
//! ```
//!
//! - UTF-8, LF line ends, every line ends in LF (an empty file is allowed).
//! - Fields are separated by exactly one space; no leading or trailing space,
//!   no tab, no CR.
//! - `key`: the id must be `KeyId::of(public key)`, must not be a compiled
//!   release id, and must not repeat.
//! - `pin`: several per role are allowed; the same line twice is refused.
//! - Anything else refuses the whole file: the door then refuses to start
//!   (`DoorError::TrustFile`); it never skips a line it does not know.
//! - At most [`TRUST_FILE_MAX`] bytes, [`MAX_KEYS`] keys, [`MAX_PINS`] pins.
//! - A missing file (`ENOENT`) is an empty trust file: release keys only.
//!   Any other read error refuses.
//! - Before parsing, the door checks the file and every folder above it:
//!   [`check_trust_path`].
//!
//! `install` REPLACES this file (never merges) and prints every line it
//! removed (review L5).

use crate::{
    error::DoorError,
    keys::{KeyId, TrustedKey},
    role::Role,
};

pub const TRUST_FILE_MAX: usize = 64 * 1024;
pub const MAX_KEYS: usize = 64;
pub const MAX_PINS: usize = 64;

/// A `pin <role> <sha256>` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub role: Role,
    pub sha256: [u8; 32],
}

/// A parsed trust file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustFile {
    pub keys: Vec<TrustedKey>,
    pub pins: Vec<Pin>,
}

impl TrustFile {
    /// Strict parse. `release` is the compiled list ([`crate::RELEASE_KEYS`]
    /// in the door): an id that equals one is refused.
    pub fn parse(bytes: &[u8], release: &[TrustedKey]) -> Result<TrustFile, DoorError> {
        let bad = || DoorError::TrustFile;
        if bytes.len() > TRUST_FILE_MAX || std::str::from_utf8(bytes).is_err() {
            return Err(bad());
        }
        let mut trust = TrustFile::default();
        if bytes.is_empty() {
            return Ok(trust);
        }
        let body = bytes.strip_suffix(b"\n").ok_or_else(bad)?;
        for line in body.split(|&c| c == b'\n') {
            if line.is_empty() || line[0] == b'#' {
                continue;
            }
            let mut fields = line.split(|&c| c == b' ');
            let (Some(kind), Some(a), Some(b), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(bad());
            };
            match kind {
                b"key" => {
                    let id = KeyId::parse(a).ok_or_else(bad)?;
                    let public = crate::hex::decode_lower::<32>(b).ok_or_else(bad)?;
                    if KeyId::of(&public) != id
                        || release.iter().any(|k| k.id == id)
                        || trust.keys.iter().any(|k| k.id == id)
                        || trust.keys.len() == MAX_KEYS
                    {
                        return Err(bad());
                    }
                    trust.keys.push(TrustedKey { id, public });
                }
                b"pin" => {
                    let role = Role::from_name(a).ok_or_else(bad)?;
                    let sha256 = crate::hex::decode_lower::<32>(b).ok_or_else(bad)?;
                    let pin = Pin { role, sha256 };
                    if trust.pins.contains(&pin) || trust.pins.len() == MAX_PINS {
                        return Err(bad());
                    }
                    trust.pins.push(pin);
                }
                _ => return Err(bad()),
            }
        }
        Ok(trust)
    }

    /// The trusted key with this id.
    pub fn key(&self, id: &KeyId) -> Option<&TrustedKey> {
        self.keys.iter().find(|k| k.id == *id)
    }

    /// Whether any pin of `role` exists.
    pub fn has_pins(&self, role: Role) -> bool {
        self.pins.iter().any(|p| p.role == role)
    }

    /// Whether `sha256` is pinned for `role`.
    pub fn pinned(&self, role: Role, sha256: &[u8; 32]) -> bool {
        self.pins
            .iter()
            .any(|p| p.role == role && p.sha256 == *sha256)
    }
}

/// The `key` line for a public key (no LF).
pub fn key_line(public: &[u8; 32]) -> String {
    format!(
        "key {} {}",
        KeyId::of(public),
        crate::hex::encode_lower(public)
    )
}

/// The `pin` line for a payload hash (no LF).
pub fn pin_line(role: Role, sha256: &[u8; 32]) -> String {
    format!("pin {} {}", role.name(), crate::hex::encode_lower(sha256))
}

/// Read the trust file: [`crate::paths::check_root_path`] on it first
/// (`RootPath::Absent` = `Ok(None)`, any other failure is
/// [`DoorError::TrustFile`]), then read with `O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC`
/// through one descriptor (`fstat` again on it: regular, root, no g/o write),
/// at most [`TRUST_FILE_MAX`] + 1 bytes.
#[cfg(target_os = "linux")]
pub fn read_trust_file(path: &std::path::Path) -> Result<Option<Vec<u8>>, DoorError> {
    let _ = path;
    unimplemented!("iii-door crate: safe read of the trust file")
}
