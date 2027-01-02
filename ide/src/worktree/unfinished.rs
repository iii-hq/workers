//! A worktree that was never finished: this worker, or a git, was stopped while
//! it wrote the files. Git lists it all the same and shows what is missing as
//! deleted, so whoever commits everything there commits that.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::aside::{Back, bring_back};
use super::create::CHECKOUT_LIMIT;
use super::git::{At, LOOK_LIMIT, QUICK, git};
use super::list::{Listed, gone, real, refuse};
use super::mark::{admin_of, common_dir};
use super::restore::refill;
use crate::fs::error::FsError;

/// In git's own folder for a worktree while `restore` fills it from its index.
const FILLING: &str = "iii-filling";

pub fn begin_filling(admin: &Path) -> std::io::Result<()> {
    fs::write(admin.join(FILLING), b"")
}

pub fn end_filling(admin: &Path) {
    let _ = fs::remove_file(admin.join(FILLING));
}

#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// Every file was written.
    Whole,
    /// There was nothing in it, and now git does not list it any more. Its
    /// branch stays.
    Nothing,
}

/// The caller holds the worktree's folder. One with files in it that was never
/// finished is an error: nobody can say whose they are.
pub async fn settle(repo: At<'_>, worktree: &Listed) -> Result<Found, FsError> {
    // On a branch without a commit, so there are no files.
    if worktree.head.is_none() {
        return Ok(Found::Whole);
    }
    let folder = real(&worktree.path);
    let Some(admin) = admin_of(&common_dir(repo).await?, &folder) else {
        return Ok(Found::Whole);
    };
    let locked = admin.join("locked");
    let lock = fs::read_to_string(&locked).ok();
    // Git takes this one off itself when it is done.
    let by_git = lock
        .as_ref()
        .is_some_and(|why| why.trim() == "initializing");
    if !gone(&admin.join("index")) {
        // It is the last thing a checkout writes.
        if by_git {
            let _ = fs::remove_file(&locked);
        }
        if !gone(&admin.join(FILLING)) {
            filled_again(repo, &folder, &admin).await?;
        }
        return Ok(Found::Whole);
    }
    let shown = folder.display();
    let again = "look into it, and remove it with `git worktree remove --force --force` to have it made again";
    if (lock.is_some() && !by_git) || !only_link(&folder) {
        return Err(refuse(format!(
            "{shown} is not finished: its files are still being written, or that was stopped; {again}"
        )));
    }
    let begun = [locked, admin.join("index.lock")];
    if begun.iter().any(|file| is_new(file)) {
        return Err(refuse(format!(
            "{shown} is still being made, or that was stopped just now; try again in ten minutes, or {again}"
        )));
    }
    take_empty(&folder)?;
    // With its folder gone this only drops git's own notes, the lock too.
    let path = worktree.path.to_string_lossy();
    let args = ["worktree", "remove", "--force", "--force", "--", &path];
    let removed = git(repo, &args, QUICK).await?;
    if !removed.ok() {
        return Err(removed.failure());
    }
    Ok(Found::Nothing)
}

/// A `restore` was stopped. What was staged is in the index, so this one is
/// filled and not made anew.
async fn filled_again(repo: At<'_>, folder: &Path, admin: &Path) -> Result<(), FsError> {
    let shown = folder.display();
    // The lock of a worker that is gone goes.
    let back = bring_back(folder, admin).map_err(|e| FsError::from_io(&shown.to_string(), e))?;
    if back == Back::Busy {
        let why = "is being filled again right now";
        return Err(refuse(format!("{shown} {why}")));
    }
    if only_link(folder) {
        take_empty(folder)?;
        refill(repo, folder, admin).await?;
        return Ok(());
    }
    let at = At {
        dir: folder,
        ..repo
    };
    let missing = git(at, &["ls-files", "--deleted"], LOOK_LIMIT).await?;
    if !missing.all()?.is_empty() {
        return Err(refuse(format!(
            "{shown} is not finished: filling it again was stopped; `git restore .` there brings the files that are missing"
        )));
    }
    end_filling(admin);
    Ok(())
}

/// Nothing is in `folder` but the file that leads to its repository.
fn only_link(folder: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    entries.into_iter().all(|entry| {
        entry.is_ok_and(|entry| {
            entry.file_name() == ".git" && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
    })
}

/// Deletes such a folder, but never anything that came into it meanwhile.
fn take_empty(folder: &Path) -> Result<(), FsError> {
    let failed = |e| FsError::from_io(&folder.to_string_lossy(), e);
    let link: PathBuf = folder.join(".git");
    let text = match fs::read(&link) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(failed(e)),
    };
    if text.is_some() {
        fs::remove_file(&link).map_err(failed)?;
    }
    fs::remove_dir(folder).map_err(|e| {
        if let Some(text) = text {
            let _ = fs::write(&link, text);
        }
        failed(e)
    })
}

/// Whether a git that is still at work can have written it.
fn is_new(file: &Path) -> bool {
    let Ok(written) = file.symlink_metadata().and_then(|meta| meta.modified()) else {
        return false;
    };
    // A time that is still to come says nothing.
    written.elapsed().is_ok_and(|age| age < CHECKOUT_LIMIT)
}

#[cfg(test)]
#[path = "unfinished_tests.rs"]
mod tests;
