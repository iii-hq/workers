// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! The folders of the fast checkout. Clones one copy-on-write: both copies
//! share their data on disk until one of them changes. Tells whether a kept
//! one still has only the files it had, and clears out the old ones.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::index_stat::{Index, Stat, folders_of, under};

const KEPT_PER_REPOSITORY: usize = 3;
const UNUSED_REPOSITORY: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Older ones are from a crash. Writing a huge checkout can take minutes.
const ABANDONED: Duration = Duration::from_secs(24 * 60 * 60);
const ABANDONED_TRASH: Duration = Duration::from_secs(10 * 60);
const TRASH: &str = ".trash-";

/// The mode a new file gets in `dir`, which follows the process's umask.
/// `None` when `dir` cannot be written or its filesystem has no copy-on-write.
pub fn probe(dir: &Path) -> Option<String> {
    let file = dir.join(format!(".probe-{}", uuid::Uuid::new_v4()));
    let copy = file.with_extension("copy");
    let mode = fs::write(&file, "probe")
        .and_then(|()| clone(&file, &copy))
        .and_then(|()| fs::metadata(&file))
        .map(|meta| format!("{:?}", meta.permissions()));
    let _ = fs::remove_file(&copy);
    let _ = fs::remove_file(&file);
    mode.ok()
}

/// Clones a file, a symlink itself, or a whole folder to `to`, which must not
/// exist. Modes and modification times stay. After an error, part of the copy
/// may be there.
#[cfg(target_os = "macos")]
pub fn clone(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    const CLONE_NOFOLLOW: u32 = 1;
    // SAFETY: two NUL-terminated paths that outlive the call.
    match unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), CLONE_NOFOLLOW) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Linux has no call for a whole folder: the tree is made again, and each
/// file shares its data through `FICLONE` (btrfs, XFS with reflinks).
#[cfg(target_os = "linux")]
pub fn clone(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            clone(&entry.path(), &to.join(entry.file_name()))?;
        }
        fs::set_permissions(to, meta.permissions())?;
    } else if meta.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if meta.is_file() {
        let source = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(from)?;
        let copy = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)?;
        // SAFETY: both descriptors are open for the length of the call.
        if unsafe { libc::ioctl(copy.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        copy.set_permissions(meta.permissions())?;
    } else {
        return Err(io::Error::other("not a file, folder or symlink"));
    }
    set_mtime(to, Some((meta.mtime(), meta.mtime_nsec())))
}

/// Also for a symlink itself, which the standard library cannot do.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn set_mtime(path: &Path, stamp: Option<(i64, i64)>) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: plain numbers, for which zero is a valid value.
    let mut times: [libc::timespec; 2] = unsafe { std::mem::zeroed() };
    times[0].tv_nsec = libc::UTIME_OMIT as _;
    if let Some((seconds, nanoseconds)) = stamp {
        times[1].tv_sec = seconds as _;
        times[1].tv_nsec = nanoseconds as _;
    } else {
        times[1].tv_nsec = libc::UTIME_NOW as _;
    }
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    // SAFETY: a NUL-terminated path and two times that outlive the call.
    match unsafe { libc::utimensat(libc::AT_FDCWD, path.as_ptr(), times.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn set_mtime(_: &Path, _: Option<(i64, i64)>) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn clone(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Notes the times of all `folders` below `root` in the file `seal`. A file
/// that is added or removed later changes its folder's time.
pub fn seal(root: &Path, folders: &BTreeSet<&[u8]>, seal: &Path) -> io::Result<()> {
    // Set back, so that any later change shows even with a coarse clock.
    let earlier = SystemTime::now() - Duration::from_secs(3600);
    let mut seen = HashSet::new();
    let mut record = Vec::new();
    for folder in folders {
        let path = under(root, folder);
        fs::File::open(&path)?.set_modified(earlier)?;
        let stat = Stat::read(&path)?.ok_or(io::ErrorKind::NotFound)?;
        // On disk they share one spelling, whichever came first.
        if !seen.insert(stat.id) {
            return Err(io::Error::other("folder names that are one on this disk"));
        }
        record.extend_from_slice(stamp(&stat).as_bytes());
        record.push(0);
        record.extend_from_slice(folder);
        record.push(0);
    }
    fs::write(seal, record)
}

/// Whether every folder still has the time `seal` noted.
pub fn is_sealed(root: &Path, seal: &Path) -> bool {
    let Ok(record) = fs::read(seal) else {
        return false;
    };
    let fields: Vec<&[u8]> = record.split(|b| *b == 0).collect();
    let (pairs, _) = fields.as_chunks::<2>();
    !pairs.is_empty()
        && pairs.iter().all(|[time, folder]| {
            matches!(Stat::read(&under(root, folder)), Ok(Some(stat)) if stamp(&stat).as_bytes() == *time)
        })
}

fn stamp(stat: &Stat) -> String {
    format!("{}.{}", stat.mtime[0], stat.mtime[1])
}

/// A folder of this user alone, deleted again unless it was renamed away.
pub struct Staging(pub PathBuf);

pub struct Staged {
    pub staging: Staging,
    pub index: Index,
}

impl Staging {
    pub fn new(bucket: &Path) -> io::Result<Self> {
        let dir = bucket.join(format!(".staging-{}", uuid::Uuid::new_v4()));
        let mut own = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut own, 0o700);
        own.create(&dir)?;
        Ok(Self(dir))
    }

    pub fn files(&self) -> PathBuf {
        self.0.join("files")
    }

    pub fn index(&self) -> PathBuf {
        self.0.join("index")
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if fs::remove_dir(&self.0).is_err() {
            delete_aside(std::mem::take(&mut self.0));
        }
    }
}

/// A clone of the kept checkout `from` beside it, with an index that fits the
/// clone. `None`, and the kept one is gone, when somebody changed it.
pub fn stage(from: &Path) -> io::Result<Option<Staged>> {
    let (files, sealed) = (from.join("files"), from.join("seal"));
    let staging = Staging::new(from.parent().unwrap_or(from))?;
    if is_sealed(&files, &sealed) {
        clone(&files, &staging.files())?;
        let index = Index::parse(fs::read(from.join("index"))?);
        // Looked at again: a file added meanwhile may have come along.
        if let Some(mut index) = index
            && is_sealed(&files, &sealed)
            && index.restat(&staging.files(), true)?
        {
            return Ok(Some(Staged { staging, index }));
        }
    }
    tracing::warn!("a kept checkout was changed; it is not used again");
    discard(from);
    Ok(None)
}

/// Puts the clone where git registered the worktree, in one rename: moving
/// file by file would change the times the index has.
pub fn place(staged: Staged, worktree: &Path, index: &Path) -> io::Result<Staged> {
    let files = staged.staging.files();
    let (link, staged_link) = (worktree.join(".git"), files.join(".git"));
    fs::rename(&link, &staged_link)?;
    if let Err(e) = fs::rename(&files, worktree) {
        // Without it git could not remove the worktree.
        fs::rename(&staged_link, &link)?;
        return Err(e);
    }
    let new = index.with_file_name(format!("index.{}", uuid::Uuid::new_v4()));
    fs::write(&new, staged.index.bytes())?;
    fs::rename(&new, index)?;
    Ok(staged)
}

pub fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn touch(dir: &Path) {
    let _ = fs::File::open(dir).and_then(|dir| dir.set_modified(SystemTime::now()));
}

fn age(path: &Path) -> Option<Duration> {
    let modified = path.symlink_metadata().ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

/// Renamed first, so that nobody clones a half-deleted checkout.
fn discard(dir: &Path) {
    let mut trash = dir.as_os_str().to_owned();
    trash.push(format!("{TRASH}{}", uuid::Uuid::new_v4()));
    if fs::rename(dir, &trash).is_ok() {
        delete_aside(trash.into());
    }
}

/// Deleting a large checkout takes seconds; nobody waits for it. What a crash
/// leaves is found by [`tidy`].
fn delete_aside(path: PathBuf) {
    let delete = move || {
        let _ = fs::remove_dir_all(path);
    };
    let _ = std::thread::Builder::new().spawn(delete);
}

fn children(dir: &Path) -> Vec<(String, PathBuf)> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect()
}

/// Every kept checkout of a repository, the last used first.
pub fn kept_in(bucket: &Path) -> Vec<PathBuf> {
    let mut kept: Vec<_> = children(bucket)
        .into_iter()
        .filter(|(name, _)| {
            matches!(name.split_once('-'), Some((tree, settings)) if is_hex(tree, 40) && is_hex(settings, 16))
        })
        .map(|(_, path)| (age(&path), path))
        .collect();
    kept.sort();
    kept.into_iter().map(|(_, path)| path).collect()
}

/// Only touches names this module gives. What cannot be deleted now is left
/// for the next time.
pub fn tidy(cache: &Path) {
    let older = |path: &Path, limit| age(path).is_some_and(|age| age > limit);
    let leftover = |name: &str, path: &Path| {
        (name.contains(TRASH) && older(path, ABANDONED_TRASH))
            || (name.starts_with(".staging-") && older(path, ABANDONED))
    };
    for (name, path) in children(cache) {
        if name.starts_with(".probe-") && older(&path, ABANDONED) {
            let _ = fs::remove_file(&path);
        } else if leftover(&name, &path) {
            let _ = fs::remove_dir_all(&path);
        } else if !is_hex(&name, 16) {
            continue;
        } else if older(&path, UNUSED_REPOSITORY) {
            discard(&path);
        } else {
            for (name, path) in children(&path) {
                if leftover(&name, &path) {
                    let _ = fs::remove_dir_all(&path);
                }
            }
            for unused in kept_in(&path).iter().skip(KEPT_PER_REPOSITORY) {
                discard(unused);
            }
        }
    }
}

pub fn same_volume(a: &Path, b: &Path) -> bool {
    matches!((Stat::read(a), Stat::read(b)), (Ok(Some(a)), Ok(Some(b))) if a.id.0 == b.id.0)
}

/// Whether an added path would land on something that is there under another
/// spelling, as on a disk that ignores case. The disk itself is asked.
pub fn clashes_before(worktree: &Path, index: &Index, added: &[Vec<u8>]) -> bool {
    let there = |path: &[u8]| !matches!(Stat::read(&under(worktree, path)), Ok(None));
    let known = index.folders();
    added.iter().any(|path| there(path))
        || folders_of(added.iter().map(Vec::as_slice))
            .into_iter()
            .any(|folder| !known.contains(folder) && there(folder))
}

/// Whether two of the added paths ended up as one.
pub fn clash_after(worktree: &Path, added: &[Vec<u8>]) -> bool {
    let paths = || added.iter().map(Vec::as_slice);
    let mut seen = HashSet::new();
    paths()
        .chain(folders_of(paths()))
        .any(|path| match Stat::read(&under(worktree, path)) {
            Ok(Some(stat)) => !seen.insert(stat.id),
            _ => true,
        })
}

/// Runs `work` on files off the async threads. It always runs to its end, so
/// nothing is left half-renamed when the caller goes away.
pub async fn blocking<T: Send + 'static>(
    what: &str,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Option<T> {
    let result = tokio::task::spawn_blocking(work).await;
    match result.unwrap_or_else(|e| Err(io::Error::other(e))) {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(%error, "fast checkout: {what} failed");
            None
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    #[test]
    fn a_clone_has_the_same_files_modes_links_and_times() {
        let dir = tempfile::tempdir().unwrap();
        if probe(dir.path()).is_none() {
            let must = std::env::var_os("III_TEST_MUST_CLONE").is_some();
            assert!(!must, "no copy-on-write here");
            eprintln!("skipped: no copy-on-write in {}", dir.path().display());
            return;
        }
        let from = dir.path().join("from");
        fs::create_dir_all(from.join("sub/empty")).unwrap();
        fs::write(from.join("sub/tool"), "#!/bin/sh\n").unwrap();
        fs::write(from.join("nothing"), "").unwrap();
        fs::set_permissions(from.join("sub/tool"), fs::Permissions::from_mode(0o755)).unwrap();
        symlink("no/such/file", from.join("link")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(5000);
        for path in ["sub/tool", "sub"] {
            let file = fs::File::open(from.join(path)).unwrap();
            file.set_modified(old).unwrap();
        }

        let to = dir.path().join("to");
        clone(&from, &to).unwrap();
        for path in ["", "sub", "sub/empty", "sub/tool", "nothing", "link"] {
            let [a, b] = [&from, &to].map(|root| root.join(path).symlink_metadata().unwrap());
            assert_eq!(a.mode(), b.mode(), "{path}");
            // macOS gives a cloned folder a new time. Nothing here reads that one.
            if !(cfg!(target_os = "macos") && a.is_dir()) {
                assert_eq!(a.modified().unwrap(), b.modified().unwrap(), "{path}");
            }
        }
        assert_eq!(fs::read(to.join("sub/tool")).unwrap(), b"#!/bin/sh\n");
        assert_eq!(
            fs::read_link(to.join("link")).unwrap(),
            Path::new("no/such/file")
        );
        // Never over something that is there.
        assert!(clone(&from, &to).is_err());
    }

    #[test]
    fn a_seal_breaks_when_a_file_comes_or_goes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let note = dir.path().join("note");
        fs::create_dir_all(root.join("sub")).unwrap();
        let folders = BTreeSet::from([&b""[..], b"sub"]);
        assert!(!is_sealed(&root, &note));
        seal(&root, &folders, &note).unwrap();
        assert!(is_sealed(&root, &note));
        fs::write(root.join("sub/new"), "").unwrap();
        assert!(!is_sealed(&root, &note));
        seal(&root, &folders, &note).unwrap();
        fs::remove_file(root.join("sub/new")).unwrap();
        assert!(!is_sealed(&root, &note));
    }

    #[test]
    fn another_volume_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(same_volume(dir.path(), dir.path()));
        assert!(!same_volume(dir.path(), Path::new("/dev")));
        assert!(!same_volume(dir.path(), &dir.path().join("missing")));
    }
}
