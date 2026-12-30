// The checks follow T3 Code's storage clean-up. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! Ignored files of a worktree that are nowhere else, such as `.env` or a
//! local database. `git worktree remove` deletes them without asking.

use std::fs;
use std::path::{Path, PathBuf};

use super::git::{At, LOOK_LIMIT, look};
use super::list::gone;
use crate::fs::error::FsError;

/// A larger file is not compared: it counts as one that is only here.
const COMPARED: u64 = 4 << 20;
/// So many entries are looked at in the folders git names. Usually the first
/// file decides.
pub const ENTRIES: usize = 20_000;
/// The first line of a `CACHEDIR.TAG`, see <https://bford.info/cachedir/>.
const CACHE_TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// One of them, as the rest of a sentence that starts with "it". `main` is
/// the main checkout.
pub async fn ignored(worktree: At<'_>, main: &Path) -> Result<Option<String>, FsError> {
    let names = names_of_ignored(worktree).await?;
    let (folder, main) = (worktree.dir.to_path_buf(), main.to_path_buf());
    let search = move || {
        let mut left = ENTRIES;
        names.iter().find_map(|name| {
            // One that is not UTF-8 cannot be looked up.
            if name.contains(char::REPLACEMENT_CHARACTER) {
                return Some(PathBuf::from(name));
            }
            only_here(&folder, &main, Path::new(name), &mut left)
        })
    };
    let found = tokio::task::spawn_blocking(search)
        .await
        .map_err(|e| FsError::new("S216", format!("looking at ignored files failed: {e}")))?;
    Ok(found.map(|file| {
        format!(
            "has ignored files that are nowhere else, such as {}",
            file.display()
        )
    }))
}

/// Every file git ignores there, and every folder with nothing of git's in it,
/// by its name alone.
pub async fn names_of_ignored(worktree: At<'_>) -> Result<Vec<String>, FsError> {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    let out = look(worktree, &args, LOOK_LIMIT).await?;
    // A folder ends with a slash. It is named even when all in it may go, as
    // in one that only has a `node_modules`.
    let names = out.all()?.split_terminator('\0');
    Ok(names.map(|n| n.trim_end_matches('/').into()).collect())
}

/// The first file at or below `path` that would be lost. What cannot be read
/// would be.
fn only_here(folder: &Path, main: &Path, path: &Path, left: &mut usize) -> Option<PathBuf> {
    let at = folder.join(path);
    let this = || Some(path.to_path_buf());
    let Ok(meta) = at.symlink_metadata() else {
        return if gone(&at) { None } else { this() };
    };
    // The link goes, not what it points to.
    if meta.is_symlink() {
        return None;
    }
    if !meta.is_dir() {
        return if same_file(&at, &main.join(path)) {
            None
        } else {
            this()
        };
    }
    if can_be_made_again(&at) {
        // But not a clone in there, with commits of its own perhaps.
        let clone = repository_in(&at)?;
        return Some(clone.strip_prefix(folder).unwrap_or(path).to_path_buf());
    }
    let Ok(entries) = at.read_dir() else {
        return this();
    };
    for entry in entries {
        let (Ok(entry), 1..) = (entry, *left) else {
            return this();
        };
        *left -= 1;
        let found = only_here(folder, main, &path.join(entry.file_name()), left);
        if found.is_some() {
            return found;
        }
    }
    None
}

/// A folder a build fills anew.
pub fn can_be_made_again(dir: &Path) -> bool {
    dir.file_name().is_some_and(|name| name == "node_modules") || is_cache(dir)
}

/// A clone somebody keeps in there, or a package they work on. A folder that
/// cannot be read says neither, and counts as one.
pub fn repository_in(folder: &Path) -> Option<PathBuf> {
    let mut open = vec![folder.to_path_buf()];
    while let Some(folder) = open.pop() {
        let Ok(entries) = folder.read_dir() else {
            return Some(folder);
        };
        for entry in entries {
            // Of a link only the link is in there.
            let kind = entry.and_then(|entry| Ok((entry.file_type()?, entry)));
            match kind {
                Ok((_, entry)) if entry.file_name() == ".git" => return Some(folder),
                Ok((kind, entry)) if kind.is_dir() => open.push(entry.path()),
                Ok(_) => {}
                Err(_) => return Some(folder),
            }
        }
    }
    None
}

/// Whether two real files, no links, have the same content.
fn same_file(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| {
        let meta = path.symlink_metadata().ok()?;
        meta.is_file().then_some(meta.len())
    };
    let sizes = (size(a), size(b));
    matches!(sizes, (Some(a), Some(b)) if a == b && a <= COMPARED)
        && matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// A build tool says so of what it can make again; Cargo does for `target`.
fn is_cache(dir: &Path) -> bool {
    use std::io::Read;
    let tag = dir.join("CACHEDIR.TAG");
    let mut start = [0; CACHE_TAG.len()];
    tag.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && fs::File::open(&tag).is_ok_and(|mut file| file.read_exact(&mut start).is_ok())
        && start == CACHE_TAG
}
