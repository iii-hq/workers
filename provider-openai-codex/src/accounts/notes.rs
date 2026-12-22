//! What this worker writes down about its accounts, beside the list of them in
//! the folder they live in: the CLI's own files are only read. No name, no
//! e-mail and no token is in it.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::locked;
use crate::auth::Person;

/// These files have a dot in their name, which no account's folder has.
const SIGNED_IN: &str = "default.signed-in.json";
/// Held by any worker of this computer that writes a note, from its look at
/// what is there to its write. Nothing else is taken while it is held.
const LOCK: &str = "notes.lock";
/// How long it is waited for: then the note is written later.
const LOCK_WAIT: Duration = Duration::from_secs(1);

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
    /// Run between the look at the disk and the write (tests).
    #[cfg(test)]
    between: Arc<Mutex<Option<Between>>>,
}

#[cfg(test)]
type Between = Box<dyn FnOnce() + Send>;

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
            #[cfg(test)]
            between: Arc::default(),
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
        let (root, unwritten, between) =
            (self.root.clone(), self.unwritten.clone(), self.between());
        let read = move || {
            let mut unwritten = locked(&unwritten);
            let ours = settle(root.as_deref(), &name, &mut unwritten, Again::Yes, between);
            let note = ours.or_else(|| std::fs::read(root?.join(name)).ok())?;
            serde_json::from_slice(&note).ok()
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    }

    async fn write(&self, name: String, note: impl Serialize) {
        let note = serde_json::to_vec(&note).unwrap_or_default();
        let (root, unwritten, between) =
            (self.root.clone(), self.unwritten.clone(), self.between());
        let write = move || {
            let mut unwritten = locked(&unwritten);
            unwritten.insert(name.clone(), (SystemTime::now(), note));
            settle(root.as_deref(), &name, &mut unwritten, Again::No, between);
        };
        let _ = tokio::task::spawn_blocking(write).await;
    }

    #[cfg(test)]
    fn between(&self) -> Option<Between> {
        locked(&self.between).take()
    }

    #[cfg(not(test))]
    fn between(&self) -> Option<fn()> {
        None
    }
}

/// Whether a note is tried again, or new.
#[derive(Clone, Copy, PartialEq)]
enum Again {
    Yes,
    No,
}

fn just_now() -> At {
    At {
        at_ms: crate::now_ms() as u64,
    }
}

/// The note `name` that isn't on the disk yet, which goes there now if it can:
/// under [`LOCK`], and not over one another engine's worker wrote after it was
/// made, which is the later. A new one is the latest. The note, unless it gave
/// way.
fn settle(
    root: Option<&Path>,
    name: &str,
    unwritten: &mut Unwritten,
    again: Again,
    between: Option<impl FnOnce()>,
) -> Option<Vec<u8>> {
    let (at, note) = unwritten.get(name)?.clone();
    let Some(root) = root else {
        return Some(note);
    };
    let lock = lock(root);
    let theirs = std::fs::metadata(root.join(name)).and_then(|note| note.modified());
    let theirs = again == Again::Yes && theirs.is_ok_and(|written| written > at);
    if let Some(between) = between {
        between();
    }
    let written = match (&lock, theirs) {
        (_, true) => Ok(()),
        (Ok(_), false) => write(root, name, &note, at),
        (Err(error), false) => Err(std::io::Error::other(error.to_string())),
    };
    match written {
        Ok(()) => drop(unwritten.remove(name)),
        Err(error) if again == Again::No => {
            tracing::warn!(%error, name, "a note about a Codex account could not be written yet");
        }
        Err(_) => {}
    }
    (!theirs).then_some(note)
}

/// [`LOCK`], waited for for [`LOCK_WAIT`] at most.
fn lock(root: &Path) -> std::io::Result<File> {
    folder(root)?;
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(root.join(LOCK))?;
    let began = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if began.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(std::io::Error::other("another worker holds the notes"));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// Only for this user.
fn folder(root: &Path) -> std::io::Result<()> {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(root)
}

/// Whole or not at all, and written when the note was made: a later one of
/// another worker's tells by that.
fn write(root: &Path, name: &str, note: &[u8], at: SystemTime) -> std::io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(note)?;
    // Where it can't be said, it is when it was written: later, never earlier.
    let _ = file.as_file().set_modified(at);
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

    /// Two engines' workers on one computer: whoever writes waits for whoever
    /// looks before writing, and a note that can't be written yet stays known.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_is_never_written_over_a_later_one() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("accounts");
        std::fs::write(&folder, "").unwrap();
        let ours = Notes::new(Some(folder.clone()));
        ours.just_signed_in().await;
        let then = ours.signed_in().await.unwrap();
        std::fs::remove_file(&folder).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        // Another engine's worker signs somebody in while ours is about to write.
        let (runtime, theirs) = (tokio::runtime::Handle::current(), folder.clone());
        *locked(&ours.between) = Some(Box::new(move || {
            let (wrote, written) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                runtime.block_on(Notes::new(Some(theirs)).just_signed_in());
                let _ = wrote.send(());
            });
            // Long enough for it to write, if it doesn't wait.
            let _ = written.recv_timeout(std::time::Duration::from_millis(300));
        }));
        let read = ours.signed_in().await;
        let file = || std::fs::read(folder.join(SIGNED_IN)).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while serde_json::from_slice::<At>(&file()).unwrap().at_ms == then {
            assert!(std::time::Instant::now() < until, "theirs was written over");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let later = serde_json::from_slice::<At>(&file()).unwrap().at_ms;
        assert!(read == Some(then) && later > then);
        assert_eq!(ours.signed_in().await, Some(later));
        assert_eq!(
            Notes::new(Some(folder.clone())).signed_in().await,
            Some(later)
        );
        // While another holds the notes, a new one is known, and written after.
        let held = File::open(folder.join(LOCK)).unwrap();
        held.lock().unwrap();
        ours.just_signed_in().await;
        let newest = ours.signed_in().await.unwrap();
        assert!(newest > later);
        assert_eq!(
            Notes::new(Some(folder.clone())).signed_in().await,
            Some(later)
        );
        drop(held);
        assert_eq!(ours.signed_in().await, Some(newest));
        assert_eq!(Notes::new(Some(folder)).signed_in().await, Some(newest));
    }

    /// The time of a note on the disk is when it was made.
    #[tokio::test]
    async fn the_later_of_two_notes_that_waited_is_what_stays() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("accounts");
        std::fs::write(&folder, "").unwrap();
        let (ours, theirs) = (
            Notes::new(Some(folder.clone())),
            Notes::new(Some(folder.clone())),
        );
        ours.just_signed_in().await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        theirs.just_signed_in().await;
        let later = theirs.signed_in().await;
        std::fs::remove_file(&folder).unwrap();
        // The older one gets to the disk first, and gives way after.
        assert!(ours.signed_in().await < later);
        assert_eq!(theirs.signed_in().await, later);
        assert_eq!(ours.signed_in().await, later);
        // A new one is the latest, whatever a clock said before.
        let file = folder.join(SIGNED_IN);
        let ahead = SystemTime::now() + std::time::Duration::from_secs(3600);
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(ahead)
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        ours.just_signed_in().await;
        let newest = Notes::new(Some(folder)).signed_in().await;
        assert!(newest > later);
        assert_eq!(theirs.signed_in().await, newest);
    }

    #[tokio::test]
    async fn a_user_with_no_home_folder_has_notes_too() {
        let notes = Notes::new(None);
        notes.just_signed_in().await;
        assert!(notes.signed_in().await.is_some());
    }
}
