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

    fn refused(text: &str) {
        assert_eq!(
            SignatureFile::parse(text.as_bytes()),
            Err(DoorError::SignatureFormat),
            "{text:?}"
        );
    }

    fn lines() -> Vec<&'static str> {
        GOOD.lines().collect()
    }

    fn join(lines: &[&str]) -> String {
        lines.iter().map(|l| format!("{l}\n")).collect()
    }

    #[test]
    fn fields_parse() {
        let sig = SignatureFile::parse(GOOD.as_bytes()).unwrap();
        assert_eq!(
            (sig.role, sig.arch, sig.epoch),
            (Role::Jail, Arch::X86_64, 1)
        );
        assert_eq!(sig.key.as_str(), "30e136a4bc5601f4");
        assert_eq!(sig.sig[..3], [0x59, 0x94, 0x6e]);
        let vmm = GOOD
            .replace("role jail", "role vmm")
            .replace("arch x86_64", "arch aarch64")
            .replace("epoch 1", "epoch 4294967295");
        let sig = SignatureFile::parse(vmm.as_bytes()).unwrap();
        assert_eq!(
            (sig.role, sig.arch, sig.epoch),
            (Role::Vmm, Arch::Aarch64, u32::MAX)
        );
        assert_eq!(sig.to_text(), vmm);
    }

    #[test]
    fn every_line_must_be_there_once_and_in_order() {
        let good = lines();
        assert_eq!(good.len(), 6);
        for i in 0..good.len() {
            let mut deleted = good.clone();
            deleted.remove(i);
            refused(&join(&deleted));
            let mut doubled = good.clone();
            doubled.insert(i, good[i]);
            refused(&join(&doubled));
            for j in 0..good.len() {
                if i != j {
                    let mut swapped = good.clone();
                    swapped.swap(i, j);
                    refused(&join(&swapped));
                }
            }
            // Each line alone, and the file cut after each line.
            refused(&join(&good[i..=i]));
            if i + 1 < good.len() {
                refused(&join(&good[..=i]));
            }
        }
        refused("");
        refused("\n");
        refused(&format!("{GOOD}sig AAAA\n"));
    }

    #[test]
    fn every_byte_outside_the_format_is_refused() {
        // Spaces, tabs, CR, NUL around and inside every line.
        let good = lines();
        for i in 0..good.len() {
            let (keyword, value) = good[i].split_once(' ').unwrap();
            for edit in [
                format!(" {}", good[i]),
                format!("{} ", good[i]),
                format!("{}\r", good[i]),
                format!("{}\0", good[i]),
                format!("{keyword}  {value}"),
                format!("{keyword}\t{value}"),
                format!("{keyword}{value}"),
                format!("{} {value}", keyword.to_uppercase()),
                format!("{keyword} {}", value.to_uppercase()),
                format!("{keyword}: {value}"),
                format!("{keyword}={value}"),
            ] {
                if edit == good[i] {
                    continue; // to_uppercase of a value with no letter
                }
                let mut changed = good.clone();
                changed[i] = &edit;
                refused(&join(&changed));
            }
        }
        refused(&format!("\u{feff}{GOOD}"));
        refused(&GOOD.replace('\n', "\r"));
        refused(&GOOD.replacen('\n', "\n\n", 1));
    }

    #[test]
    fn values_are_exact() {
        for role in ["", "vm", "vmmm", "Vmm", "jail ", "check", "jail\0"] {
            refused(&GOOD.replace("role jail", &format!("role {role}")));
        }
        for arch in [
            "",
            "x86-64",
            "amd64",
            "arm64",
            "X86_64",
            "aarch64_be",
            "i686",
        ] {
            refused(&GOOD.replace("arch x86_64", &format!("arch {arch}")));
        }
        for epoch in [
            "",
            "00",
            "01",
            "007",
            "-0",
            "-1",
            "+1",
            "1.0",
            "1e0",
            "0x1",
            " 1",
            "1 ",
            "4294967296",
            "18446744073709551616",
            "99999999999",
            "\u{0661}",
        ] {
            refused(&GOOD.replace("epoch 1", &format!("epoch {epoch}")));
        }
        for key in [
            "",
            "30e136a4bc5601f",
            "30e136a4bc5601f40",
            "30e136a4bc5601fg",
            "30E136A4BC5601F4",
            "0x30e136a4bc5601",
            "30e136a4 c5601f4",
        ] {
            refused(&GOOD.replace("key 30e136a4bc5601f4", &format!("key {key}")));
        }
    }

    #[test]
    fn the_signature_is_88_canonical_padded_base64_characters() {
        let sig = lines()[5].strip_prefix("sig ").unwrap().to_string();
        assert_eq!(sig.len(), SIG_BASE64_LEN);
        let with = |value: &str| GOOD.replace(&sig, value);

        // Not 64 bytes: 63 (84 chars), 65 and 66 (88 chars each).
        let encode = |n: usize| {
            let mut out = [0u8; 128];
            let len = base64::engine::general_purpose::STANDARD
                .encode_slice(vec![7u8; n], &mut out)
                .unwrap();
            String::from_utf8(out[..len].to_vec()).unwrap()
        };
        for (n, len) in [(63, 84), (65, 88), (66, 88)] {
            assert_eq!(encode(n).len(), len);
            refused(&with(&encode(n)));
        }
        refused(&with(&sig[..87]));
        refused(&with(&format!("{sig}=")));
        refused(&with(&sig[..86])); // unpadded
        refused(&with(&format!("{}=", &sig[..86]))); // one '=' short
        refused(&with(&format!("{}===", &sig[..85])));
        // URL-safe alphabet, whitespace, '=' in the middle.
        for c in ['-', '_', ' ', '\t', '=', '.', '\0'] {
            let mut bad = sig.clone();
            bad.replace_range(10..11, &c.to_string());
            refused(&with(&bad));
        }
        // 64 bytes = 512 bits in 86 characters (516 bits): the last data
        // character carries 4 bits that must be zero. Only A, Q, g, w pass.
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut passed = String::new();
        for c in alphabet.chars() {
            let mut value = sig.clone();
            value.replace_range(85..86, &c.to_string());
            if SignatureFile::parse(with(&value).as_bytes()).is_ok() {
                passed.push(c);
            }
        }
        assert_eq!(passed, "AQgw");
    }

    #[test]
    fn size_limit() {
        refused(&format!("{GOOD}{}", "#".repeat(SIG_FILE_MAX)));
        let big = vec![b'a'; SIG_FILE_MAX + 1];
        assert_eq!(SignatureFile::parse(&big), Err(DoorError::SignatureFormat));
    }

    #[test]
    fn to_text_round_trips_every_field() {
        for role in crate::role::ROLES {
            for arch in [Arch::X86_64, Arch::Aarch64] {
                for epoch in [0, 1, 10, 255, 256, 65_536, u32::MAX] {
                    for sig in [[0u8; 64], [0xff; 64], core::array::from_fn(|i| i as u8)] {
                        let file = SignatureFile {
                            role,
                            arch,
                            epoch,
                            key: KeyId::of(&[epoch as u8; 32]),
                            sig,
                        };
                        let text = file.to_text();
                        assert!(text.len() <= SIG_FILE_MAX);
                        assert_eq!(SignatureFile::parse(text.as_bytes()), Ok(file));
                    }
                }
            }
        }
    }
}
