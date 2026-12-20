//! Pairing codes (company view §1.7, addendum A2): kept only in memory, one
//! per channel, single use, valid for ten minutes, and five wrong tries end the
//! code. A restart invalidates the open ones.

use std::collections::HashMap;
use std::sync::Mutex;

use sha2::{Digest, Sha256};

/// How long a code lives.
pub const TTL_MS: i64 = 10 * 60 * 1000;
/// Wrong tries a code survives.
pub const ATTEMPTS: u32 = 5;

/// No 0, O, 1 or I: a code is read from a screen and typed on a phone.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// 256 random bits: two version-4 UUIDs through SHA-256.
pub fn random_bytes() -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(uuid::Uuid::new_v4().as_bytes());
    hash.update(uuid::Uuid::new_v4().as_bytes());
    hash.finalize().into()
}

/// `iii-XXXX-XXXX`.
pub fn new_code() -> String {
    let bytes = random_bytes();
    let letters: Vec<char> = bytes
        .iter()
        .take(8)
        .map(|b| ALPHABET[usize::from(*b) % ALPHABET.len()] as char)
        .collect();
    format!(
        "iii-{}-{}",
        letters[..4].iter().collect::<String>(),
        letters[4..].iter().collect::<String>()
    )
}

/// `r_` and 128 random bits in hex: what a channel knows an item by.
pub fn new_item_ref() -> String {
    let bytes = random_bytes();
    let hex: String = bytes[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("r_{hex}")
}

struct Open {
    code: String,
    expires_at: i64,
    failed: u32,
}

/// The open codes, by channel.
#[derive(Default)]
pub struct Codes {
    open: Mutex<HashMap<String, Open>>,
}

impl Codes {
    /// A new code for the channel; an earlier one stops working.
    pub fn start(&self, channel: &str, now: i64) -> (String, i64) {
        let code = new_code();
        let expires_at = now + TTL_MS;
        self.open.lock().unwrap_or_else(|e| e.into_inner()).insert(
            channel.to_owned(),
            Open {
                code: code.clone(),
                expires_at,
                failed: 0,
            },
        );
        (code, expires_at)
    }

    /// Whether `code` is the channel's open one. A right code is spent; a wrong
    /// one counts, and the fifth ends the code.
    pub fn take(&self, channel: &str, code: &str, now: i64) -> bool {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = open.get_mut(channel) else {
            return false;
        };
        if now > entry.expires_at {
            open.remove(channel);
            return false;
        }
        let typed = iii_activity::channel::find_pairing_code(code);
        if typed.as_deref() == Some(entry.code.as_str()) {
            open.remove(channel);
            return true;
        }
        entry.failed += 1;
        if entry.failed >= ATTEMPTS {
            open.remove(channel);
        }
        false
    }

    /// Forgets the channel's code (the person unpaired).
    pub fn forget(&self, channel: &str) {
        self.open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(channel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_has_the_shape_the_workers_look_for() {
        let code = new_code();
        assert!(iii_activity::channel::is_pairing_code(&code), "{code}");
        assert_ne!(code, new_code());
        let item_ref = new_item_ref();
        assert!(
            item_ref.starts_with("r_") && item_ref.len() == 34,
            "{item_ref}"
        );
    }

    #[test]
    fn a_code_works_once() {
        let codes = Codes::default();
        let (code, _) = codes.start("slack", 0);
        assert!(!codes.take("telegram", &code, 1), "another channel's code");
        assert!(codes.take("slack", &code.to_lowercase(), 1));
        assert!(!codes.take("slack", &code, 2), "spent");
    }

    #[test]
    fn a_code_expires_after_ten_minutes() {
        let codes = Codes::default();
        let (code, expires_at) = codes.start("slack", 1000);
        assert_eq!(expires_at, 1000 + 600_000);
        assert!(!codes.take("slack", &code, expires_at + 1));
        let (code, expires_at) = codes.start("slack", 1000);
        assert!(codes.take("slack", &code, expires_at));
    }

    #[test]
    fn five_wrong_tries_end_the_code_even_for_the_right_one() {
        let codes = Codes::default();
        let (code, _) = codes.start("slack", 0);
        for _ in 0..ATTEMPTS {
            assert!(!codes.take("slack", "iii-AAAA-AAAA", 1));
        }
        assert!(!codes.take("slack", &code, 2));
        let (code, _) = codes.start("slack", 3);
        for _ in 0..ATTEMPTS - 1 {
            assert!(!codes.take("slack", "nope", 4));
        }
        assert!(
            codes.take("slack", &code, 5),
            "four wrong tries do not end it"
        );
    }

    #[test]
    fn a_new_code_replaces_the_old_one() {
        let codes = Codes::default();
        let (old, _) = codes.start("slack", 0);
        let (new, _) = codes.start("slack", 1);
        assert!(!codes.take("slack", &old, 2));
        assert!(codes.take("slack", &new, 3));
    }
}
