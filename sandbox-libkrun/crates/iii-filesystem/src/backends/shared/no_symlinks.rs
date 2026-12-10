//! Opening a share's root directory with no symlink in any part of its path.
//!
//! A root checked as canonical earlier (no symlink then) is opened later; a
//! symlink swapped into any part since, the last or a parent, must not lead
//! the share elsewhere. `O_NOFOLLOW` covers the last part only, so Linux uses
//! `openat2` with `RESOLVE_NO_SYMLINKS`, and every other case walks the path
//! part by part from `/`, each part opened with `O_NOFOLLOW` under the one
//! before it.

use std::{
    ffi::CString,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

/// Opens the directory `path` for reading if no part of it is a symlink.
/// `path` must be absolute, with no `..` part. A symlink found in any part
/// is an error that names it.
pub(crate) fn open_dir_no_symlinks(path: &Path) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    if let Some(dir) = openat2_no_symlinks(&checked(path)?) {
        return Ok(dir);
    }
    // No openat2, or it failed: the walk is as strict and names the cause.
    open_dir_walk(path)
}

fn checked(path: &Path) -> io::Result<CString> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} must be absolute, with no \"..\"", path.display()),
        ));
    }
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL byte in the path"))
}

#[cfg(target_os = "linux")]
fn openat2_no_symlinks(path: &CString) -> Option<File> {
    use super::platform::{OpenHow, RESOLVE_NO_MAGICLINKS, RESOLVE_NO_SYMLINKS, SYS_OPENAT2};
    let how = OpenHow {
        flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY) as u64,
        mode: 0,
        resolve: RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS,
    };
    let fd = unsafe {
        libc::syscall(
            SYS_OPENAT2,
            libc::AT_FDCWD,
            path.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        )
    };
    (fd >= 0).then(|| unsafe { File::from_raw_fd(fd as i32) })
}

/// The walk: `/`, then each part under the one before it with `O_NOFOLLOW`.
/// Parts above the last need search permission only where the OS has
/// `O_PATH` (Linux); elsewhere they are opened for reading.
pub(crate) fn open_dir_walk(path: &Path) -> io::Result<File> {
    checked(path)?;
    #[cfg(target_os = "linux")]
    const ABOVE: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
    #[cfg(not(target_os = "linux"))]
    const ABOVE: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY;
    const LAST: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY;

    let parts: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    let root_flags = if parts.is_empty() { LAST } else { ABOVE };
    let mut dir = open_at(libc::AT_FDCWD, c"/".to_owned(), root_flags)?;
    let mut here = PathBuf::from("/");
    for (i, part) in parts.iter().enumerate() {
        here.push(part);
        let flags = if i + 1 == parts.len() { LAST } else { ABOVE };
        let name = CString::new(part.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL byte in the path"))?;
        dir = match open_at(dir.as_raw_fd(), name.clone(), flags | libc::O_NOFOLLOW) {
            Ok(next) if is_dir(&next) => next,
            Ok(_) => return Err(not_followed(&here, path)),
            Err(_) if is_symlink_at(&dir, &name) => return Err(not_followed(&here, path)),
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", here.display()))),
        };
    }
    Ok(dir)
}

fn open_at(dir: libc::c_int, name: CString, flags: libc::c_int) -> io::Result<File> {
    let fd = unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn is_dir(file: &File) -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe {
        libc::fstat(file.as_raw_fd(), &mut st) == 0 && st.st_mode & libc::S_IFMT == libc::S_IFDIR
    }
}

fn is_symlink_at(dir: &File, name: &CString) -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0
            && st.st_mode & libc::S_IFMT == libc::S_IFLNK
    }
}

fn not_followed(part: &Path, path: &Path) -> io::Error {
    io::Error::other(format!(
        "{} is a symlink or not a directory; {} is opened with no symlink in any part",
        part.display(),
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    type Open = fn(&Path) -> io::Result<File>;
    const OPENS: [(&str, Open); 2] = [
        ("open_dir_no_symlinks", open_dir_no_symlinks),
        ("open_dir_walk", open_dir_walk),
    ];

    /// `real/a/b` and `outside/b` in a temp dir, and its canonical path.
    fn tree() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("real/a/b")).unwrap();
        std::fs::write(root.join("real/a/b/inside"), b"in").unwrap();
        std::fs::create_dir_all(root.join("outside/b")).unwrap();
        std::fs::write(root.join("outside/b/secret"), b"out").unwrap();
        (t, root)
    }

    fn is_the_dir(dir: &File, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let (a, b) = (dir.metadata().unwrap(), std::fs::metadata(path).unwrap());
        a.is_dir() && (a.dev(), a.ino()) == (b.dev(), b.ino())
    }

    #[test]
    fn a_path_with_no_symlink_opens() {
        let (_t, root) = tree();
        for (name, open) in OPENS {
            let path = root.join("real/a/b");
            let dir = open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(is_the_dir(&dir, &path), "{name}");
            let dir = open(Path::new("/")).unwrap_or_else(|e| panic!("{name}: /: {e}"));
            assert!(is_the_dir(&dir, Path::new("/")), "{name}: /");
        }
    }

    #[test]
    fn a_symlink_in_the_last_part_or_a_parent_is_refused() {
        let (_t, root) = tree();
        symlink(root.join("outside/b"), root.join("real/last")).unwrap();
        symlink(root.join("outside"), root.join("real/parent")).unwrap();
        for (name, open) in OPENS {
            for (path, link) in [
                (root.join("real/last"), root.join("real/last")),
                (root.join("real/parent/b"), root.join("real/parent")),
            ] {
                let err = open(&path).expect_err(name).to_string();
                assert!(
                    err.contains(&format!("{} is a symlink", link.display())),
                    "{name}: {err}"
                );
            }
        }
    }

    #[test]
    fn a_relative_path_a_dotdot_or_a_missing_dir_is_an_error() {
        let (_t, root) = tree();
        std::fs::write(root.join("file"), b"").unwrap();
        for (name, open) in OPENS {
            for path in [
                PathBuf::from("real/a"),
                root.join("real/a/../a"),
                root.join("missing"),
                root.join("file"),
            ] {
                assert!(open(&path).is_err(), "{name}: {}", path.display());
            }
        }
    }
}
