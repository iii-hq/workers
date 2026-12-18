//! The signature file `<binary>.iii-sig` (design section 12, replaces the
//! 5-line form of section 3). Exactly these 6 lines, each ending in LF,
//! nothing before, between or after:
//!
//! ```text
//! iii-sig v1
//! role <vmm|jail>
//! arch <x86_64|aarch64>
//! epoch <decimal u32>
//! key <16 lowercase hex>
//! sig <base64>
//! ```
//!
//! - One space between a keyword and its value; no other spaces or tabs; no CR.
//! - `epoch`: `0` or a digit 1-9 then digits, at most `4294967295` (no sign,
//!   no leading zero).
//! - `sig`: the 64-byte Ed25519 signature in standard base64 (RFC 4648
//!   alphabet `A-Z a-z 0-9 + /`), padded: exactly 88 characters ending in
//!   `==`, canonical (zero trailing bits).
//! - At most [`SIG_FILE_MAX`] bytes. Mode 0644 beside the binary; the door
//!   reads it from sig-fd.

use crate::{arch::Arch, error::DoorError, keys::KeyId, role::Role};
use base64::Engine as _;

/// The most bytes the door reads from sig-fd.
pub const SIG_FILE_MAX: usize = 1024;
/// The first line, without its LF.
pub const SIG_HEADER: &str = "iii-sig v1";
/// Length of the `sig` value.
pub const SIG_BASE64_LEN: usize = 88;

/// A parsed signature file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureFile {
    pub role: Role,
    pub arch: Arch,
    pub epoch: u32,
    pub key: KeyId,
    pub sig: [u8; 64],
}

impl SignatureFile {
    /// Strict parse of the whole file. Any difference from the format is
    /// [`DoorError::SignatureFormat`].
    pub fn parse(bytes: &[u8]) -> Result<SignatureFile, DoorError> {
        let bad = || DoorError::SignatureFormat;
        if bytes.len() > SIG_FILE_MAX {
            return Err(bad());
        }
        let body = bytes.strip_suffix(b"\n").ok_or_else(bad)?;
        let mut lines = body.split(|&c| c == b'\n');
        let mut field = |keyword: &[u8]| -> Result<&[u8], DoorError> {
            let line = lines.next().ok_or_else(bad)?;
            line.strip_prefix(keyword)
                .and_then(|rest| rest.strip_prefix(b" "))
                .ok_or_else(bad)
        };
        if field(b"iii-sig")? != b"v1" {
            return Err(bad());
        }
        let role = Role::from_name(field(b"role")?).ok_or_else(bad)?;
        let arch = Arch::from_name(field(b"arch")?).ok_or_else(bad)?;
        let epoch = parse_epoch(field(b"epoch")?).ok_or_else(bad)?;
        let key = KeyId::parse(field(b"key")?).ok_or_else(bad)?;
        let sig = decode_sig(field(b"sig")?).ok_or_else(bad)?;
        if lines.next().is_some() {
            return Err(bad());
        }
        Ok(SignatureFile {
            role,
            arch,
            epoch,
            key,
            sig,
        })
    }

    /// The file's exact text (the only form [`SignatureFile::parse`] accepts).
    pub fn to_text(&self) -> String {
        let mut sig = [0u8; SIG_BASE64_LEN];
        let n = base64::engine::general_purpose::STANDARD
            .encode_slice(self.sig, &mut sig)
            .expect("88 bytes hold 64 in base64");
        debug_assert_eq!(n, SIG_BASE64_LEN);
        format!(
            "{SIG_HEADER}\nrole {}\narch {}\nepoch {}\nkey {}\nsig {}\n",
            self.role.name(),
            self.arch.name(),
            self.epoch,
            self.key,
            std::str::from_utf8(&sig).expect("base64 is ASCII"),
        )
    }
}

/// `0`, or `[1-9][0-9]*`, as a u32.
pub fn parse_epoch(text: &[u8]) -> Option<u32> {
    let canonical = match text {
        [b'0'] => true,
        [b'1'..=b'9', rest @ ..] => rest.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !canonical || text.len() > 10 {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

fn decode_sig(text: &[u8]) -> Option<[u8; 64]> {
    if text.len() != SIG_BASE64_LEN {
        return None;
    }
    // decode_slice wants room for its estimate (66 bytes for 88 characters).
    let mut buf = [0u8; 66];
    let n = base64::engine::general_purpose::STANDARD
        .decode_slice(text, &mut buf)
        .ok()?;
    (n == 64).then(|| buf[..64].try_into().expect("64 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "iii-sig v1\nrole jail\narch x86_64\nepoch 1\nkey 30e136a4bc5601f4\n\
        sig WZRuCv9iwwZET4K7GbaUtxh5oHqe7Y3tKAIhewkCbJS+p12kYVW9W00m7UiQHbTKC/OTWDTqmcD3y3ik3Y6gDw==\n";

    #[test]
    fn round_trips() {
        let parsed = SignatureFile::parse(GOOD.as_bytes()).unwrap();
        assert_eq!(parsed.to_text(), GOOD);
    }

    #[test]
    fn refuses_every_variation() {
        let variants = [
            GOOD.trim_end().to_string(),         // no final LF
            format!("{GOOD}\n"),                 // a blank line after
            GOOD.replace('\n', "\r\n"),          // CRLF
            GOOD.replace("epoch 1", "epoch 01"), // leading zero
            GOOD.replace("epoch 1", "epoch +1"), // sign
            GOOD.replace("epoch 1", "epoch 4294967296"),
            GOOD.replace("role jail", "role  jail"),
            GOOD.replace("role jail", "role JAIL"),
            GOOD.replace("key 30e1", "key 30E1"),
            GOOD.replace("iii-sig v1", "iii-sig v2"),
            GOOD.replace("Dw==", "Dw"),        // unpadded
            GOOD.replace("Dw==", "Dx=="),      // non-zero trailing bits
            GOOD.replace("arch x86_64\n", ""), // the 5-line form of section 3
        ];
        for text in variants {
            assert_eq!(
                SignatureFile::parse(text.as_bytes()),
                Err(DoorError::SignatureFormat),
                "{text:?}"
            );
        }
        assert_eq!(parse_epoch(b"4294967295"), Some(u32::MAX));
        assert_eq!(parse_epoch(b"0"), Some(0));
    }
}
