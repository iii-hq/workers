//! The developer's signing key (dev mode, design sections 3, 12, review D1-D3).
//!
//! ```text
//! <pw_dir>/.config/iii/dev-key       64 lowercase hex (the Ed25519 32-byte seed) + LF, 65 bytes, 0600, owned by the user
//! <pw_dir>/.config/iii/dev-key.pub   64 lowercase hex (the public key) + LF, 65 bytes, 0644
//! ```
//!
//! - `<pw_dir>` comes from the passwd entry (`getpwnam`/`getpwuid`), never
//!   from `$HOME` or `$XDG_CONFIG_HOME`.
//! - Key id: `KeyId::of(public)`, as for every key.
//! - Created only by `iii-door install --trust-dev-key`, in a child that
//!   dropped fully to `SUDO_USER` (setgroups/initgroups, setresgid,
//!   setresuid); folders `.config` and `.config/iii` are made 0700 by that
//!   child when absent. The adapter never creates a key.
//! - The adapter (non-release builds only, cfg `door_dev_sign`) reads
//!   [`DEV_KEY_ENV`] when set, else the default path of its own uid. With
//!   [`DEV_KEY_ENV`] set it never falls back to the default path.
//! - Every read: `O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC`, regular file, owned by
//!   the reading uid, exactly 65 bytes; the private file must have no group
//!   or other bit.
//! - The same 65-byte form is the `--trust-key <file>` input (a `.pub`).

/// The private key, relative to the user's passwd home folder.
pub const DEV_KEY_REL: &str = ".config/iii/dev-key";
/// The public key, relative to the user's passwd home folder.
pub const DEV_PUB_REL: &str = ".config/iii/dev-key.pub";
/// Overrides the private key's path for the adapter (not for `install`:
/// sudo resets the environment; trust that key with `--trust-key`).
pub const DEV_KEY_ENV: &str = "III_DEV_SIGNING_KEY";
/// The mode of the private key file.
pub const DEV_KEY_MODE: u32 = 0o600;
/// The mode of the public key file.
pub const DEV_PUB_MODE: u32 = 0o644;
/// Size of both files: 64 hex digits and LF.
pub const KEY_FILE_LEN: usize = 65;

/// Strict parse of a 65-byte key file (seed or public key): 64 lowercase hex
/// digits and one LF.
pub fn parse_key_file(bytes: &[u8]) -> Option<[u8; 32]> {
    crate::hex::decode_lower::<32>(bytes.strip_suffix(b"\n")?)
}

/// The exact text of a key file for these 32 bytes.
pub fn key_file_text(bytes: &[u8; 32]) -> String {
    format!("{}\n", crate::hex::encode_lower(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_files_are_65_bytes() {
        let k = [0xabu8; 32];
        let text = key_file_text(&k);
        assert_eq!(text.len(), KEY_FILE_LEN);
        assert_eq!(parse_key_file(text.as_bytes()), Some(k));
        assert_eq!(parse_key_file(text.trim_end().as_bytes()), None);
        assert_eq!(parse_key_file(text.to_uppercase().as_bytes()), None);
    }

    #[test]
    fn every_other_key_file_is_refused() {
        let text = key_file_text(&[0xab; 32]);
        let hex = text.trim_end();
        for bad in [
            String::new(),
            "\n".into(),
            format!("{hex}\n\n"),
            format!("{hex}\r\n"),
            format!("{hex} \n"),
            format!(" {hex}\n"),
            format!("{}\n", &hex[..62]),
            format!("{hex}ab\n"),
            format!("0x{}\n", &hex[2..]),
            format!("\u{feff}{text}"),
        ] {
            assert_eq!(parse_key_file(bad.as_bytes()), None, "{bad:?}");
        }
    }
}
