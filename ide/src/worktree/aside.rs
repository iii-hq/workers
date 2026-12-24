//! The last moment before a worktree is deleted. Its folder first gets
//! another name, so that nobody starts anything in it any more, and is looked
//! at once more there. Whatever is found, or goes wrong, it gets its name back.
//!
//! Git's own lock on the worktree is held for that time: to git the folder is
//! gone, and `git worktree prune` would forget it. It also is what says that
//! this module did it. A folder is never touched for its name alone.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use super::fast_checkout::digest;
use super::git::{At, try_hold};
use super::list::{Listed, gone, real};
use super::mark::{self, common_dir};
use crate::fs::error::FsError;

/// What git's lock says meanwhile.
const NOTE: &str = "iii is removing this worktree; its folder has another name meanwhile";

pub struct Aside {
    folder: PathBuf,
    admin: PathBuf,
    /// Where the folder is now.
    pub place: PathBuf,
}

/// Beside `folder`, so that a rename is one step. Of one length, as the name
/// of a long branch has no room for more.
fn place_of(folder: &Path) -> PathBuf {
    let id = digest([folder.as_os_str().as_encoded_bytes()]);
    folder.with_file_name(format!(".iii-removing-{id}"))
}

fn lock_file(admin: &Path) -> PathBuf {
    admin.join("locked")
}

impl Aside {
    /// `folder` as [`real`] gives it. The caller holds it. The error is the
    /// rest of a sentence that starts with "it".
    pub fn put(folder: &Path, admin: &Path) -> Result<Self, String> {
        let place = place_of(folder);
        if !gone(&place) {
            let place = place.display();
            return Err(format!("cannot be moved aside, as there is a {place}"));
        }
        let lock = lock_file(admin);
        let mut file = match fs::File::create_new(&lock) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err("is locked".into()),
            Err(e) => return Err(format!("cannot be locked: {e}")),
        };
        if let Err(e) = file.write_all(NOTE.as_bytes()) {
            // Half a note would lock it for good.
            let _ = fs::remove_file(&lock);
            return Err(format!("cannot be locked: {e}"));
        }
        let aside = Self {
            folder: folder.to_path_buf(),
            admin: admin.to_path_buf(),
            place,
        };
        if let Err(e) = fs::rename(&aside.folder, &aside.place) {
            let _ = aside.unlock();
            return Err(format!("cannot be moved aside: {e}"));
        }
        Ok(aside)
    }

    pub fn back(&self) -> Result<(), FsError> {
        bring_back(&self.folder, &self.admin).map_err(|e| {
            let (folder, place) = (self.folder.display(), self.place.display());
            FsError::new("S216", format!("{folder} is at {place} now: {e}"))
        })?;
        Ok(())
    }

    /// Git's entry can go after this.
    pub fn unlock(&self) -> io::Result<()> {
        fs::remove_file(lock_file(&self.admin))
    }

    /// Deletes the folder. After an error part of it is still there, and can
    /// go back.
    pub async fn delete(&self) -> Result<(), FsError> {
        let place = self.place.clone();
        let deleted = tokio::task::spawn_blocking(move || delete(&place)).await;
        deleted
            .unwrap_or_else(|e| Err(io::Error::other(e)))
            .map_err(|e| {
                let folder = self.folder.display();
                FsError::new("S216", format!("not all of {folder} could be deleted: {e}"))
            })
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

/// Gives a worktree its folder back that a worker set aside and then died, or
/// takes the lock off it when the folder is where it belongs or gone for good.
/// Whether there was anything to do. The caller holds `folder`.
pub fn bring_back(folder: &Path, admin: &Path) -> io::Result<bool> {
    let lock = lock_file(admin);
    if !fs::read(&lock).is_ok_and(|note| note == NOTE.as_bytes()) {
        return Ok(false);
    }
    let place = place_of(folder);
    // Deletes an empty folder only: the very last step was missing.
    if !gone(&place) && fs::remove_dir(&place).is_err() {
        let shown = place.display();
        if !gone(folder) {
            let why = format!("its old name is taken, and it is at {shown}");
            return Err(io::Error::new(ErrorKind::AlreadyExists, why));
        }
        if !leads_to(&place, admin) {
            let why = format!("{shown} is something else by now");
            return Err(io::Error::other(why));
        }
        fs::rename(&place, folder)?;
    }
    fs::remove_file(lock)?;
    Ok(true)
}

/// Whether `folder` is the worktree git's own folder `admin` is for.
fn leads_to(folder: &Path, admin: &Path) -> bool {
    let text = fs::read_to_string(folder.join(".git")).unwrap_or_default();
    let git_dir = text.strip_prefix("gitdir: ").map(str::trim_end);
    git_dir.is_some_and(|dir| real(&folder.join(dir)) == real(admin))
}

/// [`bring_back`] for all worktrees of this worker's in a repository, but
/// those that are being removed right now. Whether any came back.
pub async fn all_back(repo: At<'_>, all: &[Listed]) -> Result<bool, FsError> {
    let locked: Vec<&Listed> = all.iter().filter(|wt| wt.locked).collect();
    if locked.is_empty() {
        return Ok(false);
    }
    let common = common_dir(repo).await?;
    let mut any = false;
    for wt in locked {
        let folder = real(&wt.path);
        let Some(_held) = try_hold(&folder) else {
            continue;
        };
        let Some(marked) = mark::of(&common, &folder) else {
            continue;
        };
        match bring_back(&folder, &marked.admin) {
            Ok(back) => any |= back,
            Err(error) => tracing::warn!(%error, "a worktree set aside could not go back"),
        }
    }
    Ok(any)
}

#[cfg(test)]
#[path = "aside_tests.rs"]
mod tests;
