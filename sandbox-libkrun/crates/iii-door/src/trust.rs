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
//!   No control character other than LF anywhere, comments included (no CR,
//!   no tab, no NUL, no DEL, no C1), and no zero-width, bidi, line separator
//!   or BOM character.
//! - Fields are separated by exactly one space; no leading or trailing space.
//! - `key`: the id must be `KeyId::of(public key)`, must not be a compiled
//!   release id or the test-only id (`keys::TEST_ONLY_KEY_ID`), and must not
//!   repeat; the key must be a canonical, torsion-free Ed25519 point
//!   (`verify::valid_public_key`).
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
        if bytes.len() > TRUST_FILE_MAX {
            return Err(bad());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
        if text.chars().any(|c| c != '\n' && hidden_char(c)) {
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
                        || id == crate::keys::TEST_ONLY_KEY_ID
                        || !crate::verify::valid_public_key(&public)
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

/// A character the file refuses: any control character (C0, DEL, C1), and
/// the format characters that hide or reorder text on a terminal (zero
/// width, bidi controls, line and paragraph separators, BOM). `install`
/// prints removed lines to root's terminal.
fn hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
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
    match crate::paths::check_root_path(path) {
        Ok(_) => {}
        Err(crate::paths::RootPath::Absent) => return Ok(None),
        Err(_) => return Err(DoorError::TrustFile),
    }
    // The folders are root's and not writable by others (checked above), so
    // only root can change the file between the check and this open; a file
    // that is gone now is refused, not taken as absent.
    read_owned(path, 0).map(Some)
}

/// One descriptor: open `O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC` (a symlink
/// fails, a FIFO does not block), `fstat`: a regular file owned by `uid`,
/// without group/other write or set-ID bits; then at most
/// [`TRUST_FILE_MAX`] + 1 bytes (more is refused).
#[cfg(target_os = "linux")]
fn read_owned(path: &std::path::Path, uid: u32) -> Result<Vec<u8>, DoorError> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    let bad = |_| DoorError::TrustFile;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(bad)?;
    let meta = file.metadata().map_err(bad)?;
    if !meta.file_type().is_file()
        || meta.uid() != uid
        || meta.mode() & 0o022 != 0
        || meta.mode() & 0o6000 != 0
    {
        return Err(DoorError::TrustFile);
    }
    let mut bytes = Vec::new();
    file.take(TRUST_FILE_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(bad)?;
    if bytes.len() > TRUST_FILE_MAX {
        return Err(DoorError::TrustFile);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(seed: u8) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes()
    }

    fn key(seed: u8) -> TrustedKey {
        TrustedKey {
            id: KeyId::of(&public(seed)),
            public: public(seed),
        }
    }

    fn parse(text: &str) -> Result<TrustFile, DoorError> {
        TrustFile::parse(text.as_bytes(), &[])
    }

    /// A good file: header comment, blank line, two keys, three pins.
    fn good() -> String {
        format!(
            "# written by iii-door install\n\n{}\n{}\n{}\n{}\n{}\n",
            key_line(&public(1)),
            key_line(&public(2)),
            pin_line(Role::Vmm, &[1; 32]),
            pin_line(Role::Jail, &[1; 32]),
            pin_line(Role::Jail, &[2; 32]),
        )
    }

    #[test]
    fn a_good_file_parses_in_order() {
        let trust = parse(&good()).unwrap();
        assert_eq!(trust.keys, vec![key(1), key(2)]);
        assert_eq!(
            trust.pins,
            vec![
                Pin {
                    role: Role::Vmm,
                    sha256: [1; 32]
                },
                Pin {
                    role: Role::Jail,
                    sha256: [1; 32]
                },
                Pin {
                    role: Role::Jail,
                    sha256: [2; 32]
                },
            ]
        );
        assert_eq!(trust.key(&key(2).id), Some(&key(2)));
        assert_eq!(trust.key(&key(3).id), None);
        assert!(trust.has_pins(Role::Vmm) && trust.has_pins(Role::Jail));
        assert!(trust.pinned(Role::Jail, &[2; 32]));
        assert!(!trust.pinned(Role::Vmm, &[2; 32]));
    }

    #[test]
    fn empty_files_comments_and_blank_lines() {
        for text in [
            "",
            "\n",
            "\n\n",
            "#\n",
            "# a comment\n",
            "# café ünïcode\n\n#x\n",
        ] {
            assert_eq!(parse(text), Ok(TrustFile::default()), "{text:?}");
        }
        let only_pin = format!("{}\n", pin_line(Role::Jail, &[9; 32]));
        let trust = parse(&only_pin).unwrap();
        assert!(trust.keys.is_empty() && !trust.has_pins(Role::Vmm));
    }

    #[test]
    fn lines_are_exact() {
        let k = public(1);
        let id = KeyId::of(&k);
        let hex = crate::hex::encode_lower(&k);
        assert_eq!(key_line(&k), format!("key {id} {hex}"));
        assert_eq!(
            pin_line(Role::Vmm, &[0xab; 32]),
            format!("pin vmm {}", "ab".repeat(32))
        );
    }

    #[test]
    fn every_malformed_file_is_refused() {
        let good = good();
        let key_1 = key_line(&public(1));
        let pin_1 = pin_line(Role::Jail, &[1; 32]);
        let hex_1 = crate::hex::encode_lower(&public(1));
        let id_1 = KeyId::of(&public(1)).to_string();
        let mut small = [0u8; 32];
        small[0] = 1; // the identity point, small order
        let test_only =
            crate::devkey::parse_key_file(include_bytes!("../tests/vectors/test-only-key.pub"))
                .unwrap();
        let mut variants: Vec<String> = vec![
            good.trim_end_matches('\n').to_string(),      // no final LF
            good.replace('\n', "\r\n"),                   // CRLF
            good.replacen("# written", "# written\r", 1), // CR inside a comment
            good.replacen("# written", "# written\t", 1), // tab inside a comment
            good.replacen("# written", "# written\0", 1), // NUL inside a comment
            good.replacen("# written", "# written\x7f", 1),
            good.replacen("# written", "# written\x0b", 1),
            good.replacen("# written", " # written", 1), // '#' not first
            good.replacen("\n\n", "\n \n", 1),           // a space-only line
            format!("{good}{key_1}\n"),                  // a key twice
            format!("{good}{pin_1}\n"),                  // a pin twice
            format!("{good}frobnicate\n"),
            format!("{good}key\n"),
            format!("{good}pin jail\n"),
            format!("{good}pin\n"),
            good.replacen("key ", "KEY ", 1),
            good.replacen("key ", "keys ", 1),
            good.replacen("key ", "key  ", 1),
            good.replacen("key ", "key\t", 1),
            good.replacen(&key_1, &format!(" {key_1}"), 1),
            good.replacen(&key_1, &format!("{key_1} "), 1),
            good.replacen(&key_1, &format!("{key_1} extra"), 1),
            good.replacen(&key_1, &format!("key {id_1}"), 1), // no key
            good.replacen(&key_1, &format!("key {}", hex_1), 1), // no id
            good.replacen(&key_1, &format!("key {} {hex_1}", id_1.to_uppercase()), 1),
            good.replacen(&key_1, &format!("key {id_1} {}", hex_1.to_uppercase()), 1),
            good.replacen(&key_1, &format!("key {id_1} {}", &hex_1[..62]), 1),
            good.replacen(&key_1, &format!("key {id_1} {hex_1}00"), 1),
            good.replacen(&key_1, &format!("key {} {hex_1}", &id_1[..15]), 1),
            good.replacen(&key_1, &format!("key {} {hex_1}", KeyId::of(&public(3))), 1), // id of another key
            good.replacen(&key_1, &key_line(&small), 1), // a small-order key under its true id
            good.replacen("pin vmm", "pin VMM", 1),
            good.replacen("pin vmm", "pin check", 1),
            good.replacen("pin vmm", "pin", 1),
            good.replacen("pin vmm ", "pin vmm  ", 1),
            good.replacen(&"01".repeat(32), &"01".repeat(31), 1),
            good.replacen(&"01".repeat(32), &"0G".repeat(32), 1),
            format!("\u{feff}{good}"), // a byte order mark
            good.replacen(&key_1, &key_line(&test_only), 1), // the test-only key
        ];
        for hidden in [
            '\u{85}', '\u{9b}', '\u{80}', '\u{9f}', '\u{61c}', '\u{200b}', '\u{200e}', '\u{2028}',
            '\u{2029}', '\u{202e}', '\u{2060}', '\u{2066}', '\u{2069}', '\u{feff}',
        ] {
            variants.push(good.replacen("# written", &format!("# written{hidden}"), 1));
        }
        let mut bad_utf8 = good.clone().into_bytes();
        bad_utf8.splice(2..2, [0xff, 0xfe]);
        for text in variants.drain(..) {
            assert_eq!(parse(&text), Err(DoorError::TrustFile), "{text:?}");
        }
        assert_eq!(TrustFile::parse(&bad_utf8, &[]), Err(DoorError::TrustFile));
        assert!(parse(&good).is_ok());
    }

    #[test]
    fn an_id_of_a_compiled_release_key_is_refused() {
        let text = format!("{}\n", key_line(&public(1)));
        assert!(TrustFile::parse(text.as_bytes(), &[key(2)]).is_ok());
        assert_eq!(
            TrustFile::parse(text.as_bytes(), &[key(2), key(1)]),
            Err(DoorError::TrustFile)
        );
    }

    #[test]
    fn limits() {
        let keys: String = (0..MAX_KEYS)
            .map(|i| format!("{}\n", key_line(&public(i as u8))))
            .collect();
        assert_eq!(parse(&keys).unwrap().keys.len(), MAX_KEYS);
        let more = format!("{keys}{}\n", key_line(&public(MAX_KEYS as u8)));
        assert_eq!(parse(&more), Err(DoorError::TrustFile));

        let pins: String = (0..MAX_PINS)
            .map(|i| format!("{}\n", pin_line(Role::Jail, &[i as u8; 32])))
            .collect();
        assert_eq!(parse(&pins).unwrap().pins.len(), MAX_PINS);
        let more = format!("{pins}{}\n", pin_line(Role::Vmm, &[0xff; 32]));
        assert_eq!(parse(&more), Err(DoorError::TrustFile));

        let comment = |len: usize| format!("#{}\n", "x".repeat(len - 2));
        assert!(parse(&comment(TRUST_FILE_MAX)).is_ok());
        assert_eq!(
            parse(&comment(TRUST_FILE_MAX + 1)),
            Err(DoorError::TrustFile)
        );
    }

    #[cfg(target_os = "linux")]
    mod read {
        use super::super::*;
        use std::os::unix::fs::PermissionsExt as _;
        use std::path::PathBuf;

        struct Dir(PathBuf);
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn dir(name: &str) -> Dir {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "iii-door-trust-{name}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Dir(path)
        }

        fn write(path: &std::path::Path, bytes: &[u8], mode: u32) {
            std::fs::write(path, bytes).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }

        fn me() -> u32 {
            // SAFETY: getuid has no preconditions.
            unsafe { libc::getuid() }
        }

        #[test]
        fn reads_one_safe_regular_file() {
            let d = dir("ok");
            let file = d.0.join("trust");
            write(&file, b"# x\n", 0o644);
            assert_eq!(read_owned(&file, me()), Ok(b"# x\n".to_vec()));
            write(&file, b"", 0o600);
            assert_eq!(read_owned(&file, me()), Ok(Vec::new()));
            let full = vec![b'#'; TRUST_FILE_MAX];
            write(&file, &full, 0o644);
            assert_eq!(read_owned(&file, me()), Ok(full));
        }

        #[test]
        fn refuses_every_unsafe_file() {
            let d = dir("bad");
            let file = d.0.join("trust");
            write(&file, b"# x\n", 0o644);
            assert_eq!(
                read_owned(&file, me().wrapping_add(1)),
                Err(DoorError::TrustFile)
            );
            for mode in [0o664, 0o646, 0o666, 0o4644, 0o2644] {
                write(&file, b"# x\n", mode);
                // The kernel may drop a set-ID bit it does not allow here.
                let set = std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
                if set != mode {
                    continue;
                }
                assert_eq!(
                    read_owned(&file, me()),
                    Err(DoorError::TrustFile),
                    "{mode:o}"
                );
            }
            write(&file, &vec![b'#'; TRUST_FILE_MAX + 1], 0o644);
            assert_eq!(read_owned(&file, me()), Err(DoorError::TrustFile));

            write(&file, b"# x\n", 0o644);
            let link = d.0.join("link");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert_eq!(read_owned(&link, me()), Err(DoorError::TrustFile));

            let fifo = d.0.join("fifo");
            let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: a valid NUL-terminated path.
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
            assert_eq!(read_owned(&fifo, me()), Err(DoorError::TrustFile));

            let sub = d.0.join("sub");
            std::fs::create_dir(&sub).unwrap();
            assert_eq!(read_owned(&sub, me()), Err(DoorError::TrustFile));
            assert_eq!(
                read_owned(&d.0.join("absent"), me()),
                Err(DoorError::TrustFile)
            );
        }
    }
}
