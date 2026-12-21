//! What this worker writes down about its accounts, beside the list of them in
//! the folder they live in: the CLI's own files are only read. No name, no
//! e-mail and no token is in it.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::locked;
use crate::auth::Person;

/// These files have a dot in their name, which no account's folder has.
const SIGNED_IN: &str = "default.signed-in.json";

fn of(account: &str) -> String {
    format!("{account}.person.json")
}

fn renewal_of(account: &str) -> String {
    format!("{account}.renewal.json")
}

pub struct Notes {
    /// `None` for a user with no home folder.
    root: Option<PathBuf>,
    /// Held while one is written.
    unwritten: Arc<Mutex<Unwritten>>,
}

/// What didn't get to the disk yet, and when it should have: whoever reads it
/// next tries again. A worker that ends before that takes it along.
type Unwritten = HashMap<String, (SystemTime, Vec<u8>)>;

#[derive(Serialize, Deserialize)]
struct At {
    at_ms: u64,
}

/// Since when an account is the person it is.
#[derive(Serialize, Deserialize)]
struct Since {
    person: String,
    since_ms: u64,
}

impl Notes {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            unwritten: Arc::default(),
        }
    }

    /// When somebody last signed in to the built-in account through these
    /// accounts, not in a terminal, on any engine of this computer.
    pub async fn signed_in(&self) -> Option<u64> {
        let at: At = self.read(SIGNED_IN.into()).await?;
        Some(at.at_ms)
    }

    pub async fn just_signed_in(&self) {
        self.write(SIGNED_IN.into(), just_now()).await;
    }

    /// Since when `account` is `person`, for sure: `written_ms`, when its file
    /// was written, unless they were seen there before.
    pub async fn since(&self, account: &str, person: &Person, written_ms: u64) -> u64 {
        let person = person.mark();
        match self.read::<Since>(of(account)).await {
            Some(seen) if seen.person == person => seen.since_ms,
            _ => {
                let since_ms = written_ms;
                self.write(of(account), Since { person, since_ms }).await;
                since_ms
            }
        }
    }

    /// `person` signed in to `account` just now, also when it was theirs.
    pub async fn just_became(&self, account: &str, person: &Person) {
        let since = Since {
            person: person.mark(),
            since_ms: crate::now_ms() as u64,
        };
        self.write(of(account), since).await;
    }

    /// When the CLI was last asked to renew `account`'s sign-in.
    pub async fn asked_to_renew(&self, account: &str) -> Option<u64> {
        let at: At = self.read(renewal_of(account)).await?;
        Some(at.at_ms)
    }

    pub async fn asking_to_renew(&self, account: &str) {
        self.write(renewal_of(account), just_now()).await;
    }

    async fn read<T: DeserializeOwned + Send + 'static>(&self, name: String) -> Option<T> {
        let (root, unwritten) = (self.root.clone(), self.unwritten.clone());
        let read = move || {
            let ours = try_again(root.as_deref(), &name, &mut locked(&unwritten));
            let note = ours.or_else(|| std::fs::read(root?.join(name)).ok())?;
            serde_json::from_slice(&note).ok()
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    }

    async fn write(&self, name: String, note: impl Serialize) {
        let note = serde_json::to_vec(&note).unwrap_or_default();
        let (root, unwritten) = (self.root.clone(), self.unwritten.clone());
        let write = move || {
            let mut unwritten = locked(&unwritten);
            match root.map(|root| write(&root, &name, &note)) {
                Some(Ok(())) => {
                    unwritten.remove(&name);
                    return;
                }
                Some(Err(error)) => {
                    tracing::warn!(%error, name, "a note about a Codex account could not be written");
                }
                None => {}
            }
            unwritten.insert(name, (SystemTime::now(), note));
        };
        let _ = tokio::task::spawn_blocking(write).await;
    }
}

fn just_now() -> At {
    At {
        at_ms: crate::now_ms() as u64,
    }
}

/// The note `name` that isn't on the disk yet, which it goes to now if it can.
/// Not over one another engine's worker wrote since: that is the later.
fn try_again(root: Option<&Path>, name: &str, unwritten: &mut Unwritten) -> Option<Vec<u8>> {
    let (at, note) = unwritten.get(name)?.clone();
    let Some(root) = root else {
        return Some(note);
    };
    let theirs = std::fs::metadata(root.join(name)).and_then(|note| note.modified());
    let theirs = theirs.is_ok_and(|written| written > at);
    if theirs || write(root, name, &note).is_ok() {
        unwritten.remove(name);
    }
    (!theirs).then_some(note)
}

/// Whole or not at all, and only for this user.
fn write(root: &Path, name: &str, note: &[u8]) -> std::io::Result<()> {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(root)?;
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(note)?;
    file.persist(root.join(name))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_cannot_be_written_is_known_and_written_as_soon_as_it_can() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("accounts");
        // There is no folder to write in, and then there is.
        std::fs::write(&folder, "").unwrap();
        let notes = Notes::new(Some(folder.clone()));
        assert_eq!(notes.signed_in().await, None);
        notes.just_signed_in().await;
        let then = notes.signed_in().await;
        assert!(then.is_some());
        let again = || Notes::new(Some(folder.clone()));
        assert_eq!(again().signed_in().await, None);
        std::fs::remove_file(&folder).unwrap();
        // The next turn asks who the account is.
        assert_eq!(notes.signed_in().await, then);
        assert_eq!(again().signed_in().await, then);
        // Not over what another engine's worker wrote meanwhile.
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "").unwrap();
        notes.just_signed_in().await;
        std::fs::remove_file(&folder).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        again().just_signed_in().await;
        let later = again().signed_in().await;
        for _ in 0..2 {
            assert_eq!(notes.signed_in().await, later);
        }
        assert_eq!(again().signed_in().await, later);
        // A user with no home folder.
        let notes = Notes::new(None);
        notes.just_signed_in().await;
        assert!(notes.signed_in().await.is_some());
    }
}
