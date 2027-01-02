//! A chat may have changed agents since it used a gateway. Look for its
//! hashed name under each entry, including entries no longer configured.
use std::io;
use std::path::Path;

use super::{ManagerOptions, PROFILES, chat_folder};

pub(crate) async fn forget(options: &ManagerOptions, chat: &str) {
    let name = chat_folder(chat);
    let roots: Vec<_> = PROFILES
        .iter()
        .filter(|kind| kind.per_chat)
        .map(|kind| (kind.name, kind.root(options)))
        .collect();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        for (agent, root) in roots {
            if let Err(error) = remove(&root, &name)
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(agent,%error,"could not remove a deleted chat's gateway folder");
            }
        }
    })
    .await
    {
        tracing::warn!(%error,"could not finish cleaning up gateway folders");
    }
}

#[cfg(unix)]
fn remove(root: &Path, name: &str) -> io::Result<()> {
    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat, unlinkat};
    use std::os::fd::OwnedFd;
    use std::path::Component;

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn empty(dir: &OwnedFd, depth: usize) -> io::Result<()> {
        if depth > 128 {
            return Err(io::Error::other("the profile is nested too deeply"));
        }
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let file = entry.file_name();
            if matches!(file.to_bytes(), b"." | b"..") {
                continue;
            }
            let stat = statat(dir, file, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
                empty(&openat(dir, file, FLAGS, Mode::empty())?, depth + 1)?;
                unlinkat(dir, file, AtFlags::REMOVEDIR)?;
            } else {
                unlinkat(dir, file, AtFlags::empty())?;
            }
        }
        Ok(())
    }

    fn remove_chat(dir: &OwnedFd, key: &std::ffi::CStr, name: &str) -> io::Result<()> {
        let parent = openat(dir, key, FLAGS, Mode::empty())?;
        let chat = openat(&parent, name, FLAGS, Mode::empty())?;
        empty(&chat, 0)?;
        unlinkat(&parent, name, AtFlags::REMOVEDIR)?;
        Ok(())
    }

    let mut dir = open("/", FLAGS, Mode::empty())?;
    for part in std::path::absolute(root)?.components() {
        match part {
            Component::RootDir => continue,
            Component::Normal(part) => dir = openat(&dir, part, FLAGS, Mode::empty())?,
            _ => return Err(io::Error::other("expected a direct gateway folder")),
        }
    }
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let key = entry.file_name();
        if matches!(key.to_bytes(), b"." | b"..") {
            continue;
        }
        let result = remove_chat(&dir, key, name);
        if let Err(error) = result
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error,"could not remove a deleted chat's gateway folder");
        }
    }
    Ok(())
}

#[cfg(windows)]
fn remove(root: &Path, name: &str) -> io::Result<()> {
    use std::fs::{self, File, OpenOptions};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    // Keep each parent open without sharing delete access. Inspect the
    // reparse point itself, including junctions, before opening a child.
    fn direct(path: &Path) -> io::Result<File> {
        const OPEN_REPARSE_POINT: u32 = 0x00200000;
        const BACKUP_SEMANTICS: u32 = 0x02000000;
        const REPARSE_POINT: u32 = 0x400;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
            return Err(io::Error::other("expected a direct gateway folder"));
        }
        Ok(file)
    }
    let root = std::path::absolute(root)?;
    let mut parents = Vec::new();
    for component in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
        parents.push(direct(component)?);
    }
    for entry in fs::read_dir(&root)? {
        let entry = entry?.path();
        let result = direct(&entry).and_then(|_parent| fs::remove_dir_all(entry.join(name)));
        if let Err(error) = result
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error,"could not remove a deleted chat's gateway folder");
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn remove(_: &Path, _: &str) -> io::Result<()> {
    Err(io::Error::other(
        "gateway cleanup is unavailable on this platform",
    ))
}
