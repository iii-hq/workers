//! Reading a package: first who it is from and what it is, then all of it or
//! nothing.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use aes_gcm::aead::{AeadInOut, KeyInit};
use aes_gcm::{Aes256Gcm, Key};
use hpke::{Deserializable, OpModeR, single_shot_open};
use tempfile::SpooledTempFile;
use zeroize::Zeroizing;

use crate::header::{BLOCK, Header, Kind, blocks};
use crate::key::{PublicKey, SecretKey};
use crate::{ENC, HELD, INFO, KEY, Kdf, Kem, Seal, TAG, nonce};

/// Content smaller than this never touches the disk.
const IN_MEMORY: usize = 1024 * 1024;

/// Why a package wasn't opened. Nothing of it was handed over.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("this is no sealed package")]
    NoPackage,
    #[error("this package has version {0} of the format, and this engine knows only version 1")]
    Version(u16),
    #[error("this package is for another engine")]
    NotForThisKey,
    #[error("this package says that it is from another engine")]
    NotFromThatKey,
    /// Changed on its way, or from somebody who isn't who they say.
    #[error("this package can't be trusted: it isn't from who it says, or it was changed")]
    Seal,
    #[error("this package is a {0:?}, and this version doesn't know what that is")]
    UnknownKind(String),
    #[error("this package has {size} bytes, over the {most} that are taken")]
    TooBig { size: u64, most: u64 },
    #[error("block {0} of this package was changed, or isn't the one that goes there")]
    Block(u64),
    #[error("this package was cut short")]
    Cut,
    #[error("this package goes on after its end")]
    GoesOn,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Fills `part`, or says that the package ended.
pub(crate) fn whole(package: &mut impl Read, part: &mut [u8]) -> Result<(), Refused> {
    package
        .read_exact(part)
        .map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => Refused::Cut,
            _ => error.into(),
        })
}

/// A package whose seal was opened: who it is from and what it is are true.
/// Its content wasn't looked at.
pub struct Incoming<R> {
    header: Header,
    kind: Kind,
    key: Zeroizing<[u8; HELD]>,
    rest: R,
}

/// Opens the seal of a package for `me`, of `from`. Whoever says that they
/// sent it is in [`Header::read`]; whether they may is for the caller to know.
pub fn unseal<R: Read>(
    mut package: R,
    me: &SecretKey,
    from: &PublicKey,
) -> Result<Incoming<R>, Refused> {
    let head = Header::take(&mut package)?;
    let header = Header::parse(&head)?;
    if header.to != *me.public() {
        return Err(Refused::NotForThisKey);
    }
    if header.from != *from {
        return Err(Refused::NotFromThatKey);
    }
    let mut enc = [0; ENC];
    let mut sealed = [0; HELD + TAG];
    whole(&mut package, &mut enc)?;
    whole(&mut package, &mut sealed)?;
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(&enc).map_err(|_| Refused::Seal)?;
    let who = OpModeR::Auth(from.hpke());
    let held = single_shot_open::<Seal, Kdf, Kem>(&who, me.hpke(), &enc, INFO, &sealed, &head);
    let held = Zeroizing::new(held.map_err(|_| Refused::Seal)?);
    let kind = Kind::from_bytes(&held[KEY..])?;
    let mut key = Zeroizing::new([0; HELD]);
    key.copy_from_slice(&held);
    Ok(Incoming {
        header,
        kind,
        key,
        rest: package,
    })
}

impl<R: Read> Incoming<R> {
    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Checks every block, up to the last one and nothing after it, and only
    /// then hands the content over. It waits in memory, or past a megabyte in a
    /// file of `folder` that has no name (on Windows, one that nobody else can
    /// open): neither a refusal nor a crash leaves anything there.
    pub fn open(mut self, most: u64, folder: &Path) -> Result<Opened, Refused> {
        let size = self.header.size;
        if size > most {
            return Err(Refused::TooBig { size, most });
        }
        let key = Key::<Aes256Gcm>::try_from(&self.key[..KEY]).expect("it has 32 bytes");
        let cipher = Aes256Gcm::new(&key);
        let mut content = tempfile::spooled_tempfile_in(IN_MEMORY, folder);
        let mut block = Zeroizing::new(vec![0; BLOCK]);
        let (mut left, last) = (size, blocks(size) - 1);
        for index in 0..=last {
            let length = usize::try_from(left).map_or(BLOCK, |left| left.min(BLOCK));
            let part = &mut block[..length];
            let mut tag = [0; TAG];
            whole(&mut self.rest, part)?;
            whole(&mut self.rest, &mut tag)?;
            left -= length as u64;
            let number = nonce(index, index == last).into();
            cipher
                .decrypt_inout_detached(&number, &[], (&mut *part).into(), &tag.into())
                .map_err(|_| Refused::Block(index))?;
            content.write_all(part)?;
        }
        if self.rest.take(1).read_to_end(&mut Vec::new())? > 0 {
            return Err(Refused::GoesOn);
        }
        content.rewind()?;
        Ok(Opened {
            header: self.header,
            kind: self.kind,
            content,
        })
    }
}

/// A package that is whole, and from who it says. There is no other way to
/// have its content: a part of one never becomes this.
#[derive(Debug)]
pub struct Opened {
    header: Header,
    kind: Kind,
    content: SpooledTempFile,
}

impl Opened {
    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
}

impl Read for Opened {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.content.read(into)
    }
}

impl Seek for Opened {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.content.seek(to)
    }
}
