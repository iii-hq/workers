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

/// A new folder `name` in `dir` with exactly `mode`, whatever the umask: made
/// 0700, then set by its own descriptor, so it is never laxer on the way.
/// EEXIST when the name is taken.
pub(super) fn new_folder(dir: &File, name: &str, mode: u32) -> io::Result<File> {
    use std::os::unix::fs::PermissionsExt;
    nix::sys::stat::mkdirat(dir, name, Mode::S_IRWXU)?;
    let made = folder(dir, name.as_ref())?;
    made.set_permissions(std::fs::Permissions::from_mode(mode))?;
    Ok(made)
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

/// How many names `move_to_unused` tries before it gives EEXIST.
const MOVE_TRIES: u32 = 64;

/// Moves `from` in `from_dir` to `name`, or `name.<n>` for the first `n`
/// free, in `dir`, and returns the name used (see [`move_new`]). A name
/// taken between the check and the move is never replaced: the next one is
/// tried, at most `MOVE_TRIES` times.
pub(super) fn move_to_unused(
    from_dir: &File,
    from: &OsStr,
    dir: &File,
    name: &str,
) -> io::Result<String> {
    move_to_unused_with(from_dir, from, dir, name, |_| {})
}

/// [`move_to_unused`]; `before` runs before each move, so a test can take
/// the name.
fn move_to_unused_with(
    from_dir: &File,
    from: &OsStr,
    dir: &File,
    name: &str,
    mut before: impl FnMut(&str),
) -> io::Result<String> {
    let mut next = 0;
    for _ in 0..MOVE_TRIES {
        let (to, n) = unused_name_from(dir, name, next)?;
        before(&to);
        match move_new(from_dir, from, dir, &to) {
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => next = n + 1,
            done => return done.map(|()| to),
        }
    }
    Err(io::Error::from_raw_os_error(libc::EEXIST))
}

/// Moves `from` to `to`, never over an entry: [`rename_new`], or where the
/// filesystem refuses its flag (see [`no_flag`]), a folder takes the place
/// of a new empty folder `to` (a rename replaces only an empty folder), and
/// a file gets the second name `to` (`linkat`), then loses the first. A
/// crash between the two steps leaves both names, never no name.
pub(super) fn move_new(from_dir: &File, from: &OsStr, dir: &File, to: &str) -> io::Result<()> {
    match rename_new(from_dir, from, dir, OsStr::new(to)) {
        Err(e) if no_flag(&e) => {}
        done => return done,
    }
    if matches!(kind(from_dir, from)?, Kind::Folder) {
        nix::sys::stat::mkdirat(dir, to, Mode::S_IRWXU)?;
        nix::fcntl::renameat(from_dir, from, dir, to).map_err(|e| {
            // Only a folder this call made, and only while empty.
            let _ = unlinkat(dir, to, UnlinkatFlags::RemoveDir);
            e.into()
        })
    } else {
        match nix::unistd::linkat(from_dir, from, dir, to, AtFlags::empty()) {
            // Review L2: SMB, exFAT and some FUSE filesystems have neither.
            Err(e)
                if [
                    Errno::EPERM,
                    Errno::ENOTSUP,
                    Errno::EOPNOTSUPP,
                    Errno::ENOSYS,
                ]
                .contains(&e) =>
            {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "this filesystem has neither a rename that never replaces nor hard links",
                ));
            }
            linked => linked?,
        }
        Ok(unlinkat(from_dir, from, UnlinkatFlags::NoRemoveDir)?)
    }
}

/// A new empty file `name` in `dir`, open to write: what was there goes first
/// (a link, or a hard link to a file elsewhere, loses only this name), so
/// nothing outside `dir` is truncated or written (review M1). A folder
/// there is an error.
pub(super) fn fresh_file(dir: &File, name: &str, mode: u32) -> io::Result<File> {
    match unlinkat(dir, name, UnlinkatFlags::NoRemoveDir) {
        Ok(()) | Err(Errno::ENOENT) => {}
        Err(e) => return Err(e.into()),
    }
    let flags =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    // `mode_t` is a u16 on macOS; `mode` holds permission bits only.
    Ok(openat(
        dir,
        name,
        flags,
        Mode::from_bits_truncate(mode as libc::mode_t),
    )?
    .into())
}

/// Replaces `name` in `dir` with a 0600 file of `data`: written to
/// `<name>.tmp`, synced, renamed over `name` and the folder synced, so a
/// crash or a full disk leaves the previous file whole.
pub(super) fn replace_file(dir: &File, name: &str, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let tmp = format!("{name}.tmp");
    // Review L7: a folder or a foreign file at the temp name is named.
    let mut file = fresh_file(dir, &tmp, 0o600)
        .map_err(|e| io::Error::new(e.kind(), format!("`{tmp}`: {e}")))?;
    file.write_all(data)?;
    file.sync_all()?;
    nix::fcntl::renameat(dir, tmp.as_str(), dir, name)?;
    dir.sync_all()
}

/// The filesystem has no rename that never replaces: NFS and ecryptfs give
/// EINVAL for any flag, a kernel before 3.15 ENOSYS, a macOS volume ENOTSUP.
fn no_flag(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported
        || e.raw_os_error().is_some_and(|n| {
            [libc::EINVAL, libc::ENOSYS, libc::ENOTSUP, libc::EOPNOTSUPP].contains(&n)
        })
}

/// `renameat` that fails with EEXIST when `to` exists.
pub(super) fn rename_new(
    from_dir: &File,
    from: &OsStr,
    to_dir: &File,
    to: &OsStr,
) -> io::Result<()> {
    #[cfg(test)]
    if let Some(n) = tests::NO_FLAG.with(std::cell::Cell::get) {
        return Err(io::Error::from_raw_os_error(n));
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::fd::AsRawFd;
        let (from, to) = (
            std::ffi::CString::new(from.as_bytes())?,
            std::ffi::CString::new(to.as_bytes())?,
        );
        // SAFETY: live descriptors and NUL-terminated names that outlive the call.
        #[cfg(target_os = "linux")]
        let done = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                from_dir.as_raw_fd(),
                from.as_ptr(),
                to_dir.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == 0;
        // SAFETY: as above.
        #[cfg(target_os = "macos")]
        let done = unsafe {
            libc::renameatx_np(
                from_dir.as_raw_fd(),
                from.as_ptr(),
                to_dir.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        } == 0;
        if done {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (from_dir, from, to_dir, to);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no rename that never replaces",
        ))
    }
}

/// A regular file `name` in `dir`, opened to read: never a link, and never
/// a FIFO that would block the open.
pub(super) fn regular_file(dir: &File, name: &OsStr) -> io::Result<File> {
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
    let file: File = openat(dir, name, flags, Mode::empty())?.into();
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// `name`, or `name.<n>` for the first `n` from `start` on (0 is `name`
/// itself) not taken in `dir`, with the `n` it took.
fn unused_name_from(dir: &File, name: &str, start: u32) -> io::Result<(String, u32)> {
    for n in start.. {
        let candidate = match n {
            0 => name.to_string(),
            n => format!("{name}.{n}"),
        };
        if matches!(kind(dir, OsStr::new(&candidate))?, Kind::Missing) {
            return Ok((candidate, n));
        }
    }
    Err(io::Error::from_raw_os_error(libc::EEXIST))
}

#[cfg(test)]
pub(super) mod tests;
