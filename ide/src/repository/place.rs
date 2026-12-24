//! The folder a repository goes to, and the one beside it that git fills
//! until it is whole. Half a clone never stands where a project is expected.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::address::Address;
use super::run::room;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::worktree::create::allowed;
use crate::worktree::git::{At, QUICK, git};
use crate::worktree::list::{gone, refuse};
use crate::worktree::usage::OnDisk;

/// `path` with its parent as it really is: no link leads out of the folders
/// that are allowed. The parent has to be there.
pub fn target(path: &str, cfg: &ShellConfig) -> Result<PathBuf, FsError> {
    let path = Path::new(path);
    // `None` as well for `..` at the end.
    let (Some(name), Some(parent), true) = (path.file_name(), path.parent(), path.is_absolute())
    else {
        return Err(refuse("path has to be the absolute path of a new folder"));
    };
    let real = parent.canonicalize();
    let real = real.map_err(|e| FsError::from_io(&parent.to_string_lossy(), e))?;
    let target = real.join(name);
    allowed(&target, cfg)?;
    Ok(target)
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
            return Err(FsError::new("S226", message));
        }
        let message = format!("{shown} is there already, and not an empty folder");
        return Err(FsError::new("S213", message));
    }
    let parent = target.parent().unwrap_or(target);
    room(parent, cfg).map_err(|full| FsError::new("S225", full.message))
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
}

fn on_disk(path: &Path) -> Option<(u64, u64)> {
    let meta = path.symlink_metadata().ok().filter(|meta| meta.is_dir())?;
    let on_disk = OnDisk::of(&meta);
    Some((on_disk.disk, on_disk.id))
}

impl Made {
    /// Beside `target`, so that the last step is a rename. To be noted before
    /// [`Self::make`].
    pub fn planned(target: &Path, id: &str) -> Self {
        Self {
            place: target.with_file_name(format!(".iii-cloning-{id}")),
            is: None,
        }
    }

    pub fn make(&mut self) -> io::Result<()> {
        fs::create_dir(&self.place)?;
        self.is = on_disk(&self.place);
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
            real.is_ok_and(|real| real == parent)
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
        // A git that was killed can still have written something.
        for _ in 0..5 {
            if gone(&self.place) {
                return Ok(());
            }
            if !self.is_at(&self.place) {
                // Never noted as made: it can only be empty.
                return fs::remove_dir(&self.place);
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
