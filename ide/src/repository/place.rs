//! The folder a repository goes to, and the one beside it that git fills
//! until it is whole. Half a clone never stands where a project is expected.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::address::Address;
use super::follow::room;
use super::process::Process;
use super::text::is_unseen;
#[cfg(windows)]
use super::windows::on_disk;
#[cfg(windows)]
pub use super::windows::plain;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::worktree::create::allowed;
use crate::worktree::git::{At, QUICK, git};
use crate::worktree::list::{gone, real, refuse};
#[cfg(not(windows))]
use crate::worktree::usage::OnDisk;

/// What this worker gives a folder git fills, and [`crate::worktree`] one it
/// deletes.
const OURS: [&str; 2] = [".iii-cloning-", ".iii-removing-"];

/// `path` with its parent as it really is: no link leads out of the folders
/// that are allowed. The parent has to be there. `own` is this worker's data
/// folder.
pub fn target(path: &str, cfg: &ShellConfig, own: &Path) -> Result<PathBuf, FsError> {
    let path = Path::new(path);
    // `None` as well for `..` at the end.
    let (Some(name), Some(parent), true) = (path.file_name(), path.parent(), path.is_absolute())
    else {
        return Err(refuse("path has to be the absolute path of a new folder"));
    };
    let folder = parent.canonicalize();
    let folder = folder.map_err(|e| FsError::from_io(&parent.to_string_lossy(), e))?;
    let folder = plain(folder);
    let target = folder.join(name);
    may_go(&target, cfg, own)?;
    Ok(target)
}

/// Whether a repository may go to `target`, a path without links. Nothing of
/// it has to be there.
pub fn may_go(target: &Path, cfg: &ShellConfig, own: &Path) -> Result<(), FsError> {
    allowed(target, cfg)?;
    for part in target.iter().map(|part| part.to_string_lossy()) {
        let ours = |start: &&str| part.to_lowercase().starts_with(*start);
        if part.chars().any(char::is_control) || is_git(&part) || OURS.iter().any(ours) {
            return Err(refuse("a repository cannot go to a folder of this name"));
        }
    }
    // Its files would be git's own settings and hooks there. Not only below
    // git's own names: a folder `origin` with a file `main` in it is
    // `origin/main` to git.
    if target.ancestors().skip(1).any(holds_a_repository) {
        return Err(refuse(
            "this folder is inside a bare repository, where git would take files of the new one \
             for its own: choose a folder outside of it",
        ));
    }
    // Both ways, as not every path has a short form.
    if target.starts_with(plain(real(own))) || real(target).starts_with(real(own)) {
        return Err(refuse("this folder is the worker's own"));
    }
    Ok(())
}

/// Whether git, or some disk, takes `name` for `.git`: with other letters,
/// with characters nobody sees, or as Windows shortens it.
fn is_git(name: &str) -> bool {
    let name: String = name.chars().filter(|c| !is_unseen(*c)).collect();
    let name = name.to_lowercase();
    // `.git::$INDEX_ALLOCATION`, and dots and spaces that are dropped.
    let name = name.split(':').next().unwrap_or_default();
    let name = name.trim_end_matches(['.', ' ']);
    let short = name.strip_prefix("git~");
    name == ".git" || short.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A bare repository, or what is in a `.git`.
fn holds_a_repository(folder: &Path) -> bool {
    folder.join("HEAD").is_file() && ["objects", "refs"].iter().all(|n| folder.join(n).is_dir())
}

/// Nothing is there, or an empty folder.
pub fn is_free(target: &Path) -> bool {
    if gone(target) {
        return true;
    }
    // Not through a link.
    let folder = target.symlink_metadata().is_ok_and(|meta| meta.is_dir());
    folder
        && target
            .read_dir()
            .is_ok_and(|mut entries| entries.next().is_none())
}

/// Before anything is fetched: the folder is free, and the disk has room.
pub async fn check(address: &Address, target: &Path, cfg: &ShellConfig) -> Result<(), FsError> {
    let shown = target.display();
    if !is_free(target) {
        if is_clone_of(address, target, cfg).await {
            let message = format!("{shown} is this repository already");
            return Err(FsError::new("S228", message));
        }
        let message = format!("{shown} is there already, and not an empty folder");
        return Err(FsError::new("S213", message));
    }
    has_room(target.parent().unwrap_or(target), cfg)
}

/// S227 when the disk of `folder` is too full for another repository.
pub fn has_room(folder: &Path, cfg: &ShellConfig) -> Result<(), FsError> {
    room(folder, cfg).map_err(|full| FsError::new("S227", full.message))
}

async fn is_clone_of(address: &Address, folder: &Path, cfg: &ShellConfig) -> bool {
    // A folder in it is another thing.
    let config = folder.join(".git/config");
    if folder.is_symlink() || !config.is_file() {
        return false;
    }
    let file = config.to_string_lossy();
    let args = ["config", "--file", &file, "--get", "remote.origin.url"];
    // Not in the folder: git only reads this one file.
    let at = At {
        dir: folder.parent().unwrap_or(folder),
        cfg,
    };
    let Ok(out) = git(at, &args, QUICK).await else {
        return false;
    };
    let origin = out.line().and_then(|url| Address::parse(url).ok());
    origin.is_some_and(|origin| origin.same_as(address))
}

/// The folder git fills. What it is on the disk is noted, so that nothing is
/// ever deleted for its name alone.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Made {
    pub place: PathBuf,
    /// The disk and the number it has there. `None` before it is made.
    is: Option<(u64, u64)>,
    /// The git that was started last to fill it.
    #[serde(default)]
    pub git: Option<Process>,
}

#[cfg(not(windows))]
pub fn plain(path: PathBuf) -> PathBuf {
    path
}

#[cfg(not(windows))]
fn on_disk(path: &Path) -> Option<(u64, u64)> {
    let meta = path.symlink_metadata().ok().filter(|meta| meta.is_dir())?;
    let on_disk = OnDisk::of(&meta);
    Some((on_disk.disk, on_disk.id))
}

impl Made {
    /// `place` itself, for what is not renamed at the end.
    pub fn of(place: PathBuf) -> Self {
        Self {
            place,
            is: None,
            git: None,
        }
    }

    /// Beside `target`, so that the last step is a rename. To be noted before
    /// [`Self::make`].
    pub fn planned(target: &Path) -> Self {
        // Another name each time: something of the last attempt may still
        // write to its own.
        let new = uuid::Uuid::new_v4().simple();
        Self::of(target.with_file_name(format!("{}{new}", OURS[0])))
    }

    pub fn make(&mut self) -> io::Result<()> {
        fs::create_dir(&self.place)?;
        self.is = on_disk(&self.place);
        if self.is.is_none() {
            // It could not be told from another one later. Only takes an empty
            // folder.
            let _ = fs::remove_dir(&self.place);
            let why = "this drive does not tell its folders apart";
            return Err(io::Error::other(why));
        }
        Ok(())
    }

    /// Whether `path` is that very folder.
    pub fn is_at(&self, path: &Path) -> bool {
        self.is.is_some() && self.is == on_disk(path)
    }

    /// Gives it the name it was made for. Looks at everything again: hours
    /// can have gone by.
    pub fn finish(&self, target: &Path, cfg: &ShellConfig) -> Result<(), FsError> {
        let same = target.parent().is_some_and(|parent| {
            let real = parent.canonicalize();
            real.is_ok_and(|real| plain(real) == parent)
        });
        if !same || !self.is_at(&self.place) {
            return Err(refuse("the folder it was to go to was moved meanwhile"));
        }
        allowed(target, cfg)?;
        if !is_free(target) {
            return Err(FsError::new("S213", "something else is there by now"));
        }
        // Takes an empty folder only. A rename does so too, but not on every
        // system.
        if !gone(target) {
            let _ = fs::remove_dir(target);
        }
        let shown = target.to_string_lossy();
        fs::rename(&self.place, target).map_err(|e| FsError::from_io(&shown, e))
    }

    /// Deletes it with all that is in it, and nothing that only has its name.
    pub fn remove(&self) -> io::Result<()> {
        // First what still writes to it, when the worker before was killed.
        if let Some(git) = &self.git {
            git.end(&self.place)?;
        }
        for _ in 0..5 {
            if gone(&self.place) {
                return Ok(());
            }
            if !self.is_at(&self.place) {
                // Never noted as made: it can only be empty.
                if self.is.is_none() {
                    return fs::remove_dir(&self.place);
                }
                // Another folder has the name by now, and ours is elsewhere.
                if on_disk(&self.place).is_some() {
                    return Ok(());
                }
                // A link, a file, or a drive that does not say.
                return Err(io::Error::other("something else has its name"));
            }
            if fs::remove_dir_all(&self.place).is_ok() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        fs::remove_dir_all(&self.place)
    }
}

/// [`Made::remove`] off the async threads.
pub async fn delete(made: Made) -> io::Result<()> {
    let deleted = tokio::task::spawn_blocking(move || made.remove()).await;
    deleted.unwrap_or_else(|e| Err(io::Error::other(e)))
}
