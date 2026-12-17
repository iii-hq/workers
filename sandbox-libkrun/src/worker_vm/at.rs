// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! File operations relative to a folder descriptor. None follows a link at
//! any level: a link is removed or skipped as itself, never its target.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;

use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat};
use nix::sys::stat::{Mode, SFlag, fstatat};
use nix::unistd::{UnlinkatFlags, unlinkat};

/// The kind of `name` in `parent`, without following a link.
pub(super) enum Kind {
    Missing,
    Folder,
    File,
    Link,
    Other,
}

pub(super) fn kind(parent: &File, name: &OsStr) -> io::Result<Kind> {
    match fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(Errno::ENOENT) => Ok(Kind::Missing),
        Err(e) => Err(e.into()),
        Ok(st) => Ok(
            match SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT {
                SFlag::S_IFDIR => Kind::Folder,
                SFlag::S_IFREG => Kind::File,
                SFlag::S_IFLNK => Kind::Link,
                _ => Kind::Other,
            },
        ),
    }
}

/// The folder `name` in `parent`: ELOOP or ENOTDIR for a link or a file.
pub(super) fn folder(parent: &File, name: &OsStr) -> io::Result<File> {
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

/// The names in `dir`, without `.` and `..`.
pub(super) fn names(dir: &File) -> io::Result<Vec<OsString>> {
    // Its own open of the folder: a copy of `dir` would share its offset.
    let mut d = nix::dir::Dir::openat(
        dir,
        ".",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    let mut names = Vec::new();
    for entry in d.iter() {
        let name = entry?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            names.push(OsStr::from_bytes(&name).to_owned());
        }
    }
    Ok(names)
}

/// Removes `name` in `parent` and, for a folder, all under it.
pub(super) fn remove(parent: &File, name: &OsStr) -> io::Result<()> {
    let flag = match kind(parent, name)? {
        Kind::Missing => return Ok(()),
        Kind::Folder => {
            clear(&folder(parent, name)?)?;
            UnlinkatFlags::RemoveDir
        }
        Kind::File | Kind::Link | Kind::Other => UnlinkatFlags::NoRemoveDir,
    };
    match unlinkat(parent, name, flag) {
        Ok(()) | Err(Errno::ENOENT) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Removes everything in `dir`.
pub(super) fn clear(dir: &File) -> io::Result<()> {
    for name in names(dir)? {
        remove(dir, &name)?;
    }
    Ok(())
}

/// `name`, or `name.<n>` for the first `n` not taken in `dir`.
pub(super) fn unused_name(dir: &File, name: &str) -> io::Result<String> {
    let free = |n: &str| kind(dir, OsStr::new(n)).map(|k| matches!(k, Kind::Missing));
    if free(name)? {
        return Ok(name.into());
    }
    for n in 1.. {
        let candidate = format!("{name}.{n}");
        if free(&candidate)? {
            return Ok(candidate);
        }
    }
    unreachable!("an unused name")
}

#[cfg(test)]
pub(super) mod tests;
