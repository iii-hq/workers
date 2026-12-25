//! Writing a package.

use std::io::{self, Read, Write};

use aes_gcm::aead::{AeadInOut, KeyInit};
use aes_gcm::{Aes256Gcm, Key};
use hpke::{OpModeS, Serializable, single_shot_seal};
use zeroize::Zeroizing;

use crate::header::{BLOCK, Header, Kind, blocks};
use crate::key::{PublicKey, SecretKey};
use crate::{HELD, INFO, KEY, Kdf, Kem, Seal, nonce};

/// Why a package wasn't made. What was written of it by then opens nowhere.
#[derive(Debug, thiserror::Error)]
pub enum NotSealed {
    /// The size is said before the content, and it had another.
    #[error("the content was to have {said} bytes, and it has {}", if *.more { "more" } else { "fewer" })]
    Size { said: u64, more: bool },
    #[error("nothing can be sealed for this key")]
    Key,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Seals `size` bytes of `content` for `to`, proven to be from `from`, into
/// `package`. The key of the blocks is made here, for this one package, and
/// is in nobody's hands after it.
pub fn seal(
    kind: Kind,
    (from, to): (&SecretKey, &PublicKey),
    size: u64,
    mut content: impl Read,
    mut package: impl Write,
) -> Result<Header, NotSealed> {
    let mut id = [0; 16];
    // The key, and the kind after it.
    let mut held = Zeroizing::new([0; HELD]);
    getrandom::fill(&mut id).map_err(io::Error::other)?;
    getrandom::fill(&mut held[..KEY]).map_err(io::Error::other)?;
    held[KEY..].copy_from_slice(&kind.to_bytes());
    let header = Header {
        id,
        from: *from.public(),
        to: *to,
        size,
    };
    let head = header.to_bytes();
    let who = OpModeS::Auth((from.hpke().clone(), from.public().hpke()));
    let sealed = single_shot_seal::<Seal, Kdf, Kem>(&who, &to.hpke(), INFO, &*held, &head);
    let (enc, sealed) = sealed.map_err(|_| NotSealed::Key)?;
    package.write_all(&head)?;
    package.write_all(&enc.to_bytes())?;
    package.write_all(&sealed)?;

    let cipher =
        Aes256Gcm::new(&Key::<Aes256Gcm>::try_from(&held[..KEY]).expect("it has 32 bytes"));
    let mut block = Zeroizing::new(vec![0; BLOCK]);
    let (mut left, last) = (size, blocks(size) - 1);
    for index in 0..=last {
        let length = usize::try_from(left).map_or(BLOCK, |left| left.min(BLOCK));
        let part = &mut block[..length];
        content
            .read_exact(part)
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => NotSealed::Size {
                    said: size,
                    more: false,
                },
                _ => error.into(),
            })?;
        left -= length as u64;
        // Before the last block is written: without it this is no package.
        if index == last && content.by_ref().take(1).read_to_end(&mut Vec::new())? > 0 {
            return Err(NotSealed::Size {
                said: size,
                more: true,
            });
        }
        let number = nonce(index, index == last).into();
        let tag = cipher.encrypt_inout_detached(&number, &[], (&mut *part).into());
        let tag = tag.map_err(|_| io::Error::other("a block can't be ciphered"))?;
        package.write_all(part)?;
        package.write_all(&tag)?;
    }
    package.flush()?;
    Ok(header)
}
