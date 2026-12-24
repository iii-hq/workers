//! What travels in clear, and the kinds.

use std::fmt;
use std::io::{self, Read};

use crate::key::PublicKey;
use crate::open::{Refused, whole};
use crate::{ENC, HELD, TAG};

const MAGIC: &[u8; 8] = b"iii-seal";
const VERSION: u16 = 1;
/// Content in each block but the last.
pub const BLOCK: usize = 64 * 1024;
/// Letters of a kind, the rest of them zeros.
pub(crate) const KIND: usize = 16;

/// What is in a package. Whoever carries it isn't told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Canvas,
    Round,
    Notes,
    Receipt,
    TakeBack,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Canvas,
        Self::Round,
        Self::Notes,
        Self::Receipt,
        Self::TakeBack,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Canvas => "canvas",
            Self::Round => "round",
            Self::Notes => "notes",
            Self::Receipt => "receipt",
            Self::TakeBack => "take-back",
        }
    }

    pub(crate) fn to_bytes(self) -> [u8; KIND] {
        let mut bytes = [0; KIND];
        bytes[..self.name().len()].copy_from_slice(self.name().as_bytes());
        bytes
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Refused> {
        let known = Self::ALL.into_iter().find(|kind| kind.to_bytes() == *bytes);
        known.ok_or_else(|| {
            // A later version's: small letters, digits and hyphens. Nothing
            // else gets into a message.
            let end = bytes.iter().position(|byte| *byte == 0);
            let (name, rest) = bytes.split_at(end.unwrap_or(bytes.len()));
            let plain = |byte: &u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
            let is_name =
                !name.is_empty() && name.iter().all(plain) && rest.iter().all(|byte| *byte == 0);
            Refused::UnknownKind(match is_name {
                true => String::from_utf8_lossy(name).into_owned(),
                false => "?".to_string(),
            })
        })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What whoever carries a package can read of it. Until the package is
/// unsealed it is only what somebody says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Made for this package alone.
    pub id: [u8; 16],
    pub from: PublicKey,
    pub to: PublicKey,
    /// Bytes of content.
    pub size: u64,
}

impl Header {
    pub(crate) const BYTES: usize = 8 + 2 + 16 + 32 + 32 + 8;

    /// The beginning of a package, to know who says that they sent it.
    pub fn read(package: &mut impl Read) -> Result<Self, Refused> {
        Self::parse(&Self::take(package)?)
    }

    pub(crate) fn take(package: &mut impl Read) -> Result<[u8; Self::BYTES], Refused> {
        let mut bytes = [0; Self::BYTES];
        let magic = whole(package, &mut bytes[..MAGIC.len()]);
        match magic {
            Err(Refused::Io(error)) => return Err(Refused::Io(error)),
            Ok(()) if bytes.starts_with(MAGIC) => {}
            _ => return Err(Refused::NoPackage),
        }
        // Of another version, the rest may be anything.
        whole(package, &mut bytes[8..10])?;
        match u16::from_be_bytes([bytes[8], bytes[9]]) {
            VERSION => {}
            version => return Err(Refused::Version(version)),
        }
        whole(package, &mut bytes[10..])?;
        Ok(bytes)
    }

    pub(crate) fn parse(bytes: &[u8; Self::BYTES]) -> Result<Self, Refused> {
        fn part<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
            bytes[at..at + N].try_into().expect("it is that long")
        }
        Ok(Self {
            id: part(bytes, 10),
            from: PublicKey::from_bytes(part(bytes, 26)),
            to: PublicKey::from_bytes(part(bytes, 58)),
            size: u64::from_be_bytes(part(bytes, 90)),
        })
    }

    pub(crate) fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        let mut at = 0;
        let parts: [&[u8]; 6] = [
            MAGIC,
            &VERSION.to_be_bytes(),
            &self.id,
            self.from.as_bytes(),
            self.to.as_bytes(),
            &self.size.to_be_bytes(),
        ];
        for part in parts {
            bytes[at..at + part.len()].copy_from_slice(part);
            at += part.len();
        }
        bytes
    }

    /// The id as people and other files write it.
    pub fn id(&self) -> String {
        self.id.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// Blocks that hold `size` bytes. An empty content has one, with nothing in
/// it.
pub(crate) fn blocks(size: u64) -> u64 {
    size.div_ceil(BLOCK as u64).max(1)
}

/// How many bytes a package of this content has: for whoever has to say it
/// before sending it.
pub fn sealed_size(content: u64) -> io::Result<u64> {
    let before = (Header::BYTES + ENC + HELD + TAG) as u64;
    let tags = blocks(content) * TAG as u64;
    let size = content.checked_add(before + tags);
    size.ok_or_else(|| io::ErrorKind::FileTooLarge.into())
}
