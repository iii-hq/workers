// Follows T3 Code's storage clean-up. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! `shell::worktree::free`: a worktree that has to stay gives back the space of
//! what a build makes again. Only a `node_modules` and folders a build tool
//! tagged as its cache, and only where git ignores them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::aside::{UNDER_WAY, is_under_way};
use super::create::allowed;
use super::elsewhere::Remotes;
use super::git::{At, hold};
use super::ignored::{ENTRIES, can_be_made_again, names_of_ignored};
use super::list::{Repository, gone, real};
use super::losses::{at_work, inside, is_another};
use super::mark;
use super::named::named;
use super::remove::{Order, marked_at, set_right};
use super::running::running;
use super::usage::measure;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::pty::PtyManager;

pub const FREE_FN_ID: &str = "shell::worktree::free";

/// Beside the worktree's mark, on its way out. Goes with the worktree, should
/// this worker die in between.
const ON_ITS_WAY: &str = "iii-freed-";
/// For looking at the files of one folder.
const LIMIT: Duration = Duration::from_secs(60);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FreeRequest {
    /// The worktree's own folder, one `shell::worktree::create` made.
    pub path: String,
    /// Only say what would go.
    #[serde(default)]
    pub dry_run: bool,
    /// Less than this is left alone.
    #[serde(default)]
    pub at_least_bytes: u64,
    /// As for `shell::worktree::remove`.
    #[serde(default)]
    pub nobody_there: bool,
}

#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Freed {
    /// The worktree's folder.
    pub path: String,
    /// The folders that went, below it. Empty when there was nothing, or too
    /// little.
    pub folders: Vec<String>,
    /// The disk space that came free. The most it can be on a disk that lets
    /// files share their space.
    pub freed_bytes: u64,
}

struct Cache {
    /// Below the worktree.
    path: PathBuf,
    bytes: u64,
}

pub async fn free(
    req: FreeRequest,
    cfg: Arc<ShellConfig>,
    terminals: Option<PtyManager>,
) -> Result<Freed, FsError> {
    let folder = real(Path::new(&req.path));
    let _one_at_a_time = hold(&folder).await;
    let repository = Repository::of(named(&req.path, &cfg).await?, &cfg).await?;
    allowed(&folder, &cfg)?;
    let (_, marked) = marked_at(&repository, &folder)?;
    let admin = &marked.admin;
    let shown = folder.display().to_string();
    let stays = |why: String| FsError::new("S224", format!("{shown} stays as it is: it {why}"));
    if !req.dry_run {
        set_right(&folder, &marked)?;
    } else if is_under_way(admin) {
        return Err(FsError::new("S224", format!("{shown} stays: {UNDER_WAY}")));
    }
    let worktree = At {
        dir: &folder,
        cfg: &cfg,
    };
    let order = Order {
        remotes: &Remotes::default(),
        terminals: terminals.as_ref(),
        nobody_there: req.nobody_there,
        dry_run: req.dry_run,
    };
    let mut why = at_work(admin);
    if !gone(&admin.join("locked")) {
        why.push("is locked".into());
    }
    why.extend(inside(&repository.all, &folder, &folder));
    why.extend(is_another(worktree, admin).await?);
    why.extend(running(&folder, &folder, &order).await);
    if let Some(why) = why.into_iter().next() {
        return Err(stays(why));
    }

    let names = names_of_ignored(worktree).await?;
    let top = folder.clone();
    let found = blocking(move || Ok(found(&top, &names))).await?;
    let bytes = found.iter().map(|cache| cache.bytes).sum::<u64>();
    let nothing = Freed {
        path: shown.clone(),
        ..Freed::default()
    };
    if found.is_empty() || bytes < req.at_least_bytes {
        return Ok(nothing);
    }
    let folders = |found: &[Cache]| {
        let paths = found.iter().map(|cache| cache.path.to_string_lossy());
        paths.map(|path| path.into_owned()).collect()
    };
    if req.dry_run {
        return Ok(Freed {
            folders: folders(&found),
            freed_bytes: bytes,
            ..nothing
        });
    }
    // The look at the files can have taken a while.
    if let Some(why) = running(&folder, &folder, &order).await {
        return Err(stays(why));
    }
    let (top, admin) = (folder.clone(), admin.clone());
    let went = blocking(move || Ok(take_out(&top, &admin, found))).await?;
    Ok(Freed {
        folders: folders(&went),
        freed_bytes: went.iter().map(|cache| cache.bytes).sum(),
        ..nothing
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, FsError> {
    let failed = |why: String| FsError::new("S216", format!("freeing space failed: {why}"));
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|e| failed(e.to_string()))?
        .map_err(|e| failed(e.to_string()))
}

/// The topmost of them, each with the space it would give back.
fn found(folder: &Path, names: &[String]) -> Vec<Cache> {
    let (mut all, mut left) = (Vec::new(), ENTRIES);
    for name in names {
        // One that is not UTF-8 cannot be looked up.
        if !name.contains(char::REPLACEMENT_CHARACTER) {
            look(folder, PathBuf::from(name), &mut left, &mut all);
        }
    }
    let sized = |path: PathBuf| {
        let usage = measure(&folder.join(&path), LIMIT);
        let bytes = usage.frees_bytes;
        Cache { path, bytes }
    };
    all.retain(|path| !holds_repository(&folder.join(path)));
    all.into_iter().map(sized).collect()
}

/// A clone somebody keeps in there, or a package they work on. A folder that
/// cannot be read says neither, and stays as well.
fn holds_repository(folder: &Path) -> bool {
    let mut open = vec![folder.to_path_buf()];
    while let Some(folder) = open.pop() {
        let Ok(entries) = folder.read_dir() else {
            return true;
        };
        for entry in entries {
            // Of a link only the link is in there.
            let kind = entry.and_then(|entry| Ok((entry.file_type()?, entry)));
            match kind {
                Ok((_, entry)) if entry.file_name() == ".git" => return true,
                Ok((kind, entry)) if kind.is_dir() => open.push(entry.path()),
                Ok(_) => {}
                Err(_) => return true,
            }
        }
    }
    false
}

fn look(folder: &Path, path: PathBuf, left: &mut usize, all: &mut Vec<PathBuf>) {
    let at = folder.join(&path);
    // Through no link, and into no repository of its own: that is somebody's.
    let is_dir = at.symlink_metadata().is_ok_and(|meta| meta.is_dir());
    if !is_dir || !gone(&at.join(".git")) {
        return;
    }
    if can_be_made_again(&at) {
        all.push(path);
        return;
    }
    for entry in at.read_dir().into_iter().flatten().flatten() {
        if *left == 0 {
            return;
        }
        *left -= 1;
        look(folder, path.join(entry.file_name()), left, all);
    }
}

/// Moves each out of the worktree first, which is one step: nobody finds half of
/// one. Gives those that went.
fn take_out(folder: &Path, admin: &Path, found: Vec<Cache>) -> Vec<Cache> {
    sweep_up(admin);
    let mut went = Vec::new();
    for cache in found {
        let at = folder.join(&cache.path);
        let place = admin.join(format!("{ON_ITS_WAY}{}", uuid::Uuid::new_v4().simple()));
        // That it went is no use of the worktree.
        let above = at.parent().map(Path::to_path_buf);
        let time = above
            .as_ref()
            .and_then(|dir| dir.metadata().ok()?.modified().ok());
        // On another disk it stays: it could only go piece by piece.
        if let Err(error) = fs::rename(&at, &place) {
            tracing::warn!(%error, "a folder a build can make again could not be moved out");
            continue;
        }
        if let (Some(dir), Some(time)) = (above, time)
            && let Ok(dir) = fs::File::open(dir)
        {
            let _ = dir.set_modified(time);
        }
        went.push(cache);
    }
    sweep_up(admin);
    if !went.is_empty() {
        let bytes = went.iter().map(|cache| cache.bytes).sum();
        mark::note_freed(admin, bytes);
    }
    went
}

/// What is on its way out, also of a worker that died.
fn sweep_up(admin: &Path) {
    for entry in admin.read_dir().into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(ON_ITS_WAY)
            && let Err(error) = fs::remove_dir_all(entry.path())
        {
            tracing::warn!(%error, "what was moved out of a worktree is not all deleted yet");
        }
    }
}

// Elsewhere every worktree may still be worked in.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "caches_tests.rs"]
mod tests;
