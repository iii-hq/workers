//! `ties.json`: which person signed in on a machine with which key.
//!
//! Providers change their keys, some every few weeks. The ID token of a sign-in
//! from before can't be checked any more then, and everybody would have to sign
//! in again. So a tie that was checked once is remembered. It stands in for the
//! first ID token's nonce and for nothing else: the newest ID token still has to
//! be valid, and the machine's signature right.
//!
//! No provider's key is remembered: one that it took back stops counting here.
//! Whoever was removed from the team stays out, tie or not: `identity` says so.
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::files;

/// Forgotten when it wasn't used for so long, in seconds.
const UNUSED: i64 = 90 * 86_400;
/// A use is written down once a day at most.
const WRITTEN: i64 = 86_400;
/// The most ties kept; the ones used longest ago go first.
const MOST: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    pub issuer: String,
    pub client_id: String,
    pub subject: String,
    /// The fingerprint of the machine's key.
    pub machine: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Used {
    #[serde(flatten)]
    tie: Tie,
    /// Seconds since 1970.
    used_at: i64,
}

pub struct Ties {
    path: PathBuf,
    /// `None` until the file was read.
    known: Mutex<Option<Vec<Used>>>,
}

impl Ties {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            known: Mutex::new(None),
        }
    }

    /// A file that can't be read is said and counts as empty: people sign in
    /// again, and nobody gets in by it.
    fn read(&self) -> Vec<Used> {
        let path = self.path.display();
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                tracing::warn!(%path, %error, "ties.json cannot be read");
                return Vec::new();
            }
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            tracing::warn!(%path, "ties.json is not one of this worker's");
            Vec::new()
        })
    }

    fn with<T>(&self, run: impl FnOnce(&mut Vec<Used>) -> (T, bool)) -> T {
        let mut known = self.known.lock().unwrap_or_else(|held| held.into_inner());
        let ties = known.get_or_insert_with(|| self.read());
        let (result, changed) = run(ties);
        if changed {
            let bytes = serde_json::to_vec_pretty(ties).expect("ties serialize");
            if let Err(error) = files::write_private(&self.path, &bytes) {
                let path = self.path.display();
                tracing::warn!(%path, %error, "ties.json cannot be written; people may have to sign in again later");
            }
        }
        result
    }

    /// Whether this tie was checked before, and used in the last 90 days.
    pub fn knows(&self, tie: &Tie, now: i64) -> bool {
        self.with(|ties| {
            let fits = |used: &Used| used.tie == *tie && now - used.used_at < UNUSED;
            (ties.iter().any(fits), false)
        })
    }

    /// After a whole check, or a use of one that is known.
    pub fn used(&self, tie: Tie, now: i64) {
        self.with(|ties| {
            match ties.iter_mut().find(|used| used.tie == tie) {
                Some(used) if now - used.used_at < WRITTEN => return ((), false),
                Some(used) => used.used_at = now,
                None => ties.push(Used { tie, used_at: now }),
            }
            ties.retain(|used| now - used.used_at < UNUSED);
            if ties.len() > MOST {
                ties.sort_by_key(|used| std::cmp::Reverse(used.used_at));
                ties.truncate(MOST);
            }
            ((), true)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tie(subject: &str) -> Tie {
        Tie {
            issuer: "https://login.example.com".into(),
            client_id: "iii-team".into(),
            subject: subject.into(),
            machine: "ab12".into(),
        }
    }

    #[test]
    fn a_tie_is_all_of_it_and_ends_unused() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("ties.json");
        let ties = Ties::new(path.clone());
        assert!(!ties.knows(&tie("ada"), 0));
        ties.used(tie("ada"), 0);
        // Also after a restart.
        let ties = Ties::new(path.clone());
        assert!(ties.knows(&tie("ada"), 100));
        let (mut machine, mut client, mut issuer) = (tie("ada"), tie("ada"), tie("ada"));
        machine.machine = "cd34".into();
        client.client_id = "console".into();
        issuer.issuer = "https://evil.example".into();
        for other in [tie("bo"), machine, client, issuer] {
            assert!(!ties.knows(&other, 100), "{other:?}");
        }
        assert!(ties.knows(&tie("ada"), UNUSED - 1));
        assert!(!ties.knows(&tie("ada"), UNUSED));
        ties.used(tie("ada"), UNUSED - 1);
        assert!(ties.knows(&tie("ada"), UNUSED));
        // Another one's use throws out what is too old.
        ties.used(tie("bo"), 3 * UNUSED);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("ada"));
    }

    #[test]
    fn a_broken_file_lets_nobody_in() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("ties.json");
        std::fs::write(&path, "{").unwrap();
        assert!(!Ties::new(path).knows(&tie("ada"), 0));
    }
}
