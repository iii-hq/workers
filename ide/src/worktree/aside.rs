//! The last moment before a worktree is deleted. Its folder first gets
//! another name, so that nobody starts anything in it any more, and is looked
//! at once more there. Whatever is found, or goes wrong, it gets its name back.
//!
//! Git's own lock on the worktree is there for that time: to git the folder is
//! gone, and `git worktree prune` would forget it. What it says is how this
//! module knows its own work: a folder is never touched for its name alone.
//! The lock's file is also locked for the system, for as long as the worker
//! that did it lives, so that no other one takes the folder for left behind.

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::create::allowed;
use super::fast_checkout::digest;
use super::git::{At, try_hold};
use super::list::{Listed, gone, real};
use super::mark::{self, common_dir};
use crate::fs::error::FsError;

/// What git's lock says meanwhile.
const NOTE: &str = "iii is removing this worktree; its folder has another name meanwhile";

/// What a dry run says of a worktree that is aside. The rest of a sentence, as
/// in `Fate::Stays`.
pub const UNDER_WAY: &str =
    "it is being removed, or that broke off; without dry_run it is set right first";

pub struct Aside {
    folder: PathBuf,
    admin: PathBuf,
    /// Where the folder is now.
    pub place: PathBuf,
    /// Git's lock, locked for the system until this is dropped.
    lock: Arc<fs::File>,
}

fn id_of(folder: &Path) -> String {
    digest([folder.as_os_str().as_encoded_bytes()])
}

/// Beside `folder`, so that a rename is one step. Of one length, as the name
/// of a long branch has no room for more.
fn place_of(folder: &Path) -> PathBuf {
    folder.with_file_name(format!(".iii-removing-{}", id_of(folder)))
}

fn lock_file(admin: &Path) -> PathBuf {
    admin.join("locked")
}

/// Git's lock for the worktree, there in one step with all of [`NOTE`] in it and
/// locked for the system: a worker that ends in between leaves none that nobody
/// knows. `AlreadyExists` when somebody else locked it.
fn locked_with_note(admin: &Path) -> io::Result<fs::File> {
    #[cfg(test)]
    if FULL.get() && admin.join(mark::RESERVE).exists() {
        return Err(ErrorKind::StorageFull.into());
    }
    let made = |path: &Path| {
        let file = fs::File::create_new(path)?;
        let written = file.try_lock().map_err(io::Error::from);
        match written.and_then(|()| (&file).write_all(NOTE.as_bytes())) {
            Ok(()) => Ok(file),
            Err(e) => {
                // An empty one would keep the worktree locked for good.
                drop(file);
                let _ = fs::remove_file(path);
                Err(e)
            }
        }
    };
    let draft = admin.join(format!("iii-lock-{}", uuid::Uuid::new_v4().simple()));
    let file = made(&draft);
    let linked = file.and_then(|file| {
        fs::hard_link(&draft, lock_file(admin))?;
        Ok(file)
    });
    let _ = fs::remove_file(&draft);
    match linked {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => made(&lock_file(admin)),
        done => done,
    }
}

/// Whether a worker began to remove the worktree and has not ended. Changes
/// nothing, unlike [`bring_back`].
pub fn is_under_way(admin: &Path) -> bool {
    fs::read_to_string(lock_file(admin)).is_ok_and(|note| note == NOTE)
}

/// Why a worktree could not be set aside.
struct Failed {
    /// The rest of a sentence that starts with "it".
    why: String,
    /// The disk had no room for the lock or the note.
    full: bool,
}

impl Failed {
    fn new(why: impl Into<String>) -> Self {
        let (why, full) = (why.into(), false);
        Self { why, full }
    }

    fn of(what: &str, e: &io::Error) -> Self {
        let full = matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded);
        let why = format!("{what}: {e}");
        Self { why, full }
    }
}

#[cfg(test)]
thread_local! {
    /// For as long as there is a reserve, the disk is full.
    pub static FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Aside {
    /// `folder` as [`real`] gives it. The caller holds it. The error is the
    /// rest of a sentence that starts with "it".
    pub fn put(folder: &Path, admin: &Path) -> Result<Self, String> {
        let put = match Self::try_put(folder, admin) {
            Err(failed) if failed.full && mark::give_up_reserve(admin) => {
                let again = Self::try_put(folder, admin);
                if again.is_err() {
                    mark::reserve(admin);
                }
                again
            }
            put => put,
        };
        put.map_err(|failed| failed.why)
    }

    fn try_put(folder: &Path, admin: &Path) -> Result<Self, Failed> {
        let place = place_of(folder);
        if !gone(&place) {
            let place = place.display();
            let why = format!("cannot be moved aside, as there is a {place}");
            return Err(Failed::new(why));
        }
        let aside = Self {
            folder: folder.to_path_buf(),
            admin: admin.to_path_buf(),
            place,
            lock: Arc::new(take(admin)?),
        };
        if let Err(why) = aside.start() {
            let _ = aside.unlock();
            return Err(why);
        }
        Ok(aside)
    }

    fn start(&self) -> Result<(), Failed> {
        let noted = note_down(&self.folder, &self.admin);
        noted.map_err(|e| Failed::of("cannot be moved aside, as that cannot be noted", &e))?;
        let moved = fs::rename(&self.folder, &self.place);
        moved.map_err(|e| Failed::of("cannot be moved aside", &e))
    }

    pub fn back(&self) -> Result<(), FsError> {
        restore(&self.folder, &self.admin).map_err(|e| {
            let (folder, place) = (self.folder.display(), self.place.display());
            FsError::new("S216", format!("{folder} is at {place} now: {e}"))
        })
    }

    /// Git's entry can go after this.
    pub fn unlock(&self) -> io::Result<()> {
        unlock(&self.folder, &self.admin)
    }

    /// Deletes the folder. After an error part of it is still there, and can
    /// go back.
    pub async fn delete(&self) -> Result<(), FsError> {
        // The deletion goes on when nobody waits for it any more, and the
        // lock has to last as long.
        let (place, lock) = (self.place.clone(), self.lock.clone());
        let work = move || {
            let deleted = delete(&place);
            drop(lock);
            deleted
        };
        let deleted = tokio::task::spawn_blocking(work).await;
        deleted
            .unwrap_or_else(|e| Err(io::Error::other(e)))
            .map_err(|e| {
                let folder = self.folder.display();
                let why = format!("not all of {folder} could be deleted: {e}");
                let how = "Run `git restore .` there to bring back missing tracked files.";
                FsError::new("S216", format!("{why}. {how}"))
            })
    }
}

/// Git's lock on a worktree, for this worker. The error is the rest of a
/// sentence that starts with "it".
fn take(admin: &Path) -> Result<fs::File, Failed> {
    locked_with_note(admin).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => Failed::new("is locked"),
        _ => Failed::of("cannot be locked", &e),
    })
}

/// The same lock while a worktree's folder is made again: another worker that
/// is removing it can't take what is new for the old one. One that was left by
/// a worker that died goes with the next [`bring_back`].
pub struct Filling {
    folder: PathBuf,
    admin: PathBuf,
    _lock: fs::File,
}

impl Filling {
    pub fn begin(folder: &Path, admin: &Path) -> Result<Self, String> {
        Ok(Self {
            _lock: take(admin).map_err(|failed| failed.why)?,
            folder: folder.to_path_buf(),
            admin: admin.to_path_buf(),
        })
    }
}

impl Drop for Filling {
    fn drop(&mut self) {
        if let Err(error) = unlock(&self.folder, &self.admin) {
            tracing::warn!(%error, "git's lock on a worktree could not be taken off");
        }
    }
}

/// `.git` goes last: what is left without it could not go back.
fn delete(place: &Path) -> io::Result<()> {
    let link = place.join(".git");
    let entries: Vec<fs::DirEntry> = fs::read_dir(place)?.collect::<Result<_, _>>()?;
    for entry in entries {
        let path = entry.path();
        if path == link {
            continue;
        }
        // Not through a link: that is a file here.
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    let text = fs::read(&link)?;
    fs::remove_file(&link)?;
    fs::remove_dir(place).inspect_err(|_| {
        // Something new is in it.
        let _ = fs::write(&link, text);
    })
}

/// What [`bring_back`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Back {
    /// Nothing of this module's.
    Nothing,
    /// The folder is where it belongs again, or gone for good, and the lock
    /// is off.
    Done,
    /// A worker, this one or another, is removing it right now.
    Busy,
}

/// Gives a worktree its folder back that a worker set aside and then died, or
/// takes the lock off it when the folder is not aside. The caller holds
/// `folder`.
pub fn bring_back(folder: &Path, admin: &Path) -> io::Result<Back> {
    let path = lock_file(admin);
    let Ok(mut lock) = fs::File::open(&path) else {
        return Ok(Back::Nothing);
    };
    let mut note = String::new();
    if lock.read_to_string(&mut note).is_err() || note != NOTE {
        return Ok(Back::Nothing);
    }
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(Back::Busy),
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    // Whoever had it until now may have ended, and taken it off.
    if !is_at(&lock, &path) {
        return Ok(Back::Nothing);
    }
    restore(folder, admin)?;
    Ok(Back::Done)
}

/// The caller has the lock.
fn restore(folder: &Path, admin: &Path) -> io::Result<()> {
    let place = place_of(folder);
    // `remove_dir` takes an empty folder only: here the very last step of a
    // deletion was missing.
    if !gone(&place) && fs::remove_dir(&place).is_err() {
        let shown = place.display();
        if !leads_to(&place, admin) {
            let why = format!("{shown} is something else by now");
            return Err(io::Error::other(why));
        }
        // And here a server that still runs made its folder again.
        if !gone(folder) && fs::remove_dir(folder).is_err() {
            let why = format!("its old name is taken, and it is at {shown}");
            return Err(io::Error::new(ErrorKind::AlreadyExists, why));
        }
        fs::rename(&place, folder)?;
    }
    unlock(folder, admin)?;
    // It stays, so it can be removed another time.
    mark::reserve(admin);
    Ok(())
}

fn unlock(folder: &Path, admin: &Path) -> io::Result<()> {
    fs::remove_file(lock_file(admin))?;
    // Without the lock the note says nothing any more.
    let _ = fs::remove_file(note_of(folder));
    Ok(())
}

/// Whether `path` still is the file that was opened there.
#[cfg(unix)]
fn is_at(file: &fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |meta: &fs::Metadata| (meta.dev(), meta.ino());
    matches!((file.metadata(), path.symlink_metadata()), (Ok(a), Ok(b)) if id(&a) == id(&b))
}

#[cfg(not(unix))]
fn is_at(_: &fs::File, path: &Path) -> bool {
    !gone(path)
}

/// Whether `folder` is the worktree git's own folder `admin` is for.
fn leads_to(folder: &Path, admin: &Path) -> bool {
    let text = fs::read_to_string(folder.join(".git")).unwrap_or_default();
    let git_dir = text.strip_prefix("gitdir: ").map(str::trim_end);
    git_dir.is_some_and(|dir| real(&folder.join(dir)) == real(admin))
}

/// [`bring_back`] for all worktrees of this worker's in a repository, but
/// those that are being removed right now, and those where this worker may
/// change nothing any more. Whether any came back.
pub async fn all_back(repo: At<'_>, all: &[Listed]) -> Result<bool, FsError> {
    let locked: Vec<&Listed> = all.iter().filter(|wt| wt.locked).collect();
    if locked.is_empty() {
        return Ok(false);
    }
    let common = common_dir(repo).await?;
    let mut any = false;
    for wt in locked {
        let folder = real(&wt.path);
        if allowed(&folder, repo.cfg).is_err() {
            continue;
        }
        let Some(_held) = try_hold(&folder) else {
            continue;
        };
        let Some(marked) = mark::of(&common, &folder) else {
            continue;
        };
        match bring_back(&folder, &marked.admin) {
            Ok(back) => any |= back == Back::Done,
            Err(error) => tracing::warn!(%error, "a worktree set aside could not go back"),
        }
    }
    Ok(any)
}

/// One move, in this worker's own data folder: the next start brings the
/// folder back also when nobody asks for anything in that repository.
#[derive(Deserialize, Serialize)]
struct Moved {
    folder: PathBuf,
    admin: PathBuf,
}

#[cfg(not(test))]
fn notes() -> PathBuf {
    iii_worker_paths::resolve_path("data/shell/worktrees-aside")
}

/// Each test has its own thread, and must not find what another one left.
#[cfg(test)]
fn notes() -> PathBuf {
    thread_local!(static NOTES: tempfile::TempDir = tempfile::tempdir().unwrap());
    NOTES.with(|dir| dir.path().to_path_buf())
}

fn note_of(folder: &Path) -> PathBuf {
    notes().join(format!("{}.json", id_of(folder)))
}

fn note_down(folder: &Path, admin: &Path) -> io::Result<()> {
    let (folder, admin) = (folder.to_path_buf(), admin.to_path_buf());
    let note = note_of(&folder);
    fs::create_dir_all(notes())?;
    fs::write(note, serde_json::to_vec(&Moved { folder, admin })?)
}

/// For the worker's start: [`bring_back`] for everything this worker had
/// aside when it died.
pub fn bring_all_back() {
    let notes = fs::read_dir(notes()).into_iter().flatten().flatten();
    for note in notes.map(|entry| entry.path()) {
        let text = fs::read(&note).unwrap_or_default();
        let Ok(Moved { folder, admin }) = serde_json::from_slice(&text) else {
            continue;
        };
        let Some(_held) = try_hold(&folder) else {
            continue;
        };
        match bring_back(&folder, &admin) {
            // Not when the disk with all of it is only not connected.
            Ok(Back::Nothing) => {
                let repository = admin.ancestors().nth(2);
                if gone(&place_of(&folder)) && repository.is_some_and(Path::exists) {
                    let _ = fs::remove_file(&note);
                }
            }
            Ok(Back::Done | Back::Busy) => {}
            Err(error) => tracing::warn!(%error, "a worktree set aside could not go back"),
        }
    }
}

#[cfg(test)]
#[path = "aside_tests.rs"]
mod tests;
