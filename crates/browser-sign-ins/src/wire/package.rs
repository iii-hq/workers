use std::fmt;

use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem, OpModeR, OpModeS, Serializable};
use zeroize::Zeroizing;

use super::{Code, Refusal, Words, content};
use crate::SiteCookies;

const VERSION: u8 = 1;
const HEAD: usize = 17;
const SENDER_KEY: usize = 32;
const TAG: usize = 16;
/// The largest package, in bytes.
pub const MAX_PACKAGE: usize = 4 * 1024 * 1024;

pub(super) type PrivateKey = <X25519HkdfSha256 as Kem>::PrivateKey;

/// A package on its way: nobody but the receiver can read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub package: Vec<u8>,
    pub words: Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealError {
    /// The code's key is none that can be used.
    BadKey,
    TooLarge,
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadKey => "That code can't be used. Make a new one.",
            Self::TooLarge => "That is too much at once. Pick fewer sites.",
        })
    }
}

impl std::error::Error for SealError {}

/// What HPKE binds the package to: the exact code, its secret included.
fn info(code: &Code) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(
        [
            b"iii-sign-ins-1 package\0".as_slice(),
            code.text().as_bytes(),
        ]
        .concat(),
    )
}

/// The cookies of these sites, for the maker of the code only. A cookie the
/// format can't carry is counted as left out in `sites`.
pub fn seal(code: &Code, sites: &mut [SiteCookies]) -> Result<Sealed, SealError> {
    let content = content::write(sites).ok_or(SealError::TooLarge)?;
    if HEAD + SENDER_KEY + content.len() + TAG > MAX_PACKAGE {
        return Err(SealError::TooLarge);
    }
    let receiver = <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(code.key())
        .map_err(|_| SealError::BadKey)?;
    let mut package = vec![VERSION];
    package.extend(code.id());
    let (sender_key, sealed) = hpke::single_shot_seal::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
        &OpModeS::Base,
        &receiver,
        &info(code),
        &content,
        &package,
    )
    .map_err(|_| SealError::BadKey)?;
    let sender_key = sender_key.to_bytes();
    package.extend_from_slice(&sender_key);
    package.extend(sealed);
    Ok(Sealed {
        package,
        words: Words::of(code, &sender_key),
    })
}

/// A package taken apart, not yet opened.
pub(super) struct Parts<'a> {
    head: &'a [u8],
    sender_key: &'a [u8],
    sealed: &'a [u8],
}

/// The `id` of the code a package was made for, after the checks that need no
/// code: its size and its version.
pub fn package_id(package: &[u8]) -> Result<[u8; 16], Refusal> {
    Parts::cut(package).map(|parts| {
        let mut id = [0u8; 16];
        id.copy_from_slice(&parts.head[1..]);
        id
    })
}

/// The same of one that is still arriving: `None` until it has said so.
pub fn id_at_start(start: &[u8]) -> Result<Option<[u8; 16]>, Refusal> {
    if start.first().is_some_and(|&version| version != VERSION) {
        return Err(Refusal::OtherVersion);
    }
    Ok(start.get(1..HEAD).and_then(|id| id.try_into().ok()))
}

impl<'a> Parts<'a> {
    pub(super) fn of(package: &'a [u8], code: &Code) -> Result<Self, Refusal> {
        let parts = Self::cut(package)?;
        // Not a secret: whoever carries the package sees it.
        if parts.head[1..] != code.id() {
            return Err(Refusal::OtherCode);
        }
        Ok(parts)
    }

    fn cut(package: &'a [u8]) -> Result<Self, Refusal> {
        if package.len() > MAX_PACKAGE {
            return Err(Refusal::TooLarge);
        }
        if package.len() < HEAD + SENDER_KEY + TAG {
            return Err(Refusal::Malformed);
        }
        let (head, rest) = package.split_at(HEAD);
        let (sender_key, sealed) = rest.split_at(SENDER_KEY);
        if head[0] != VERSION {
            return Err(Refusal::OtherVersion);
        }
        Ok(Self {
            head,
            sender_key,
            sealed,
        })
    }

    pub(super) fn words(&self, code: &Code) -> Words {
        Words::of(code, self.sender_key)
    }

    pub(super) fn open(&self, code: &Code, key: &PrivateKey) -> Result<Vec<SiteCookies>, Refusal> {
        let sender_key = <X25519HkdfSha256 as Kem>::EncappedKey::from_bytes(self.sender_key)
            .map_err(|_| Refusal::NotOpened)?;
        let content = hpke::single_shot_open::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
            &OpModeR::Base,
            key,
            &sender_key,
            &info(code),
            self.sealed,
            self.head,
        )
        .map_err(|_| Refusal::NotOpened)?;
        content::read(&Zeroizing::new(content), code).ok_or(Refusal::BadContent)
    }
}
