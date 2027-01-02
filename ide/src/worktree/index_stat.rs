// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! Rewrites the stat data in a git index, so that git trusts files it did not
//! write itself without reading them again.

use std::collections::{BTreeSet, HashSet};
use std::fs::Metadata;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

const HEADER: usize = 12;
const ENTRY_FIXED: usize = 62;
const CHECKSUM: usize = 20;
const MODE: usize = 24;
const FLAGS: usize = 60;
const ASSUME_VALID: u16 = 0x8000;
const EXTENDED: u16 = 0x4000;
const STAGE: u16 = 0x3000;
const NAME_LENGTH: u16 = 0x0fff;
const SKIP_WORKTREE: u16 = 0x4000;
/// These let git trust an entry unseen, or point at another index.
const UNSAFE_EXTENSIONS: [&[u8]; 4] = [b"link", b"FSMN", b"sdir", b"UNTR"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Executable,
    Symlink,
    /// In an index: a submodule.
    Folder,
    Other,
}

impl Kind {
    fn of(mode: u32) -> Self {
        match mode & 0o170000 {
            0o100000 if mode & 0o111 != 0 => Kind::Executable,
            0o100000 => Kind::File,
            0o120000 => Kind::Symlink,
            0o040000 | 0o160000 => Kind::Folder,
            _ => Kind::Other,
        }
    }
}

/// What git records about a file, each field cut to 32 bits as git does.
pub struct Stat {
    pub kind: Kind,
    /// Device and inode in full: the same for two names of one file.
    pub id: (u64, u64),
    pub mtime: [u32; 2],
    ctime: [u32; 2],
    owner: [u32; 2],
    size: u32,
}

impl Stat {
    /// `None` when nothing is there. Never follows a symlink.
    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        match path.symlink_metadata() {
            Ok(meta) => Self::of(&meta).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    #[cfg(unix)]
    fn of(meta: &Metadata) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            kind: Kind::of(meta.mode()),
            id: (meta.dev(), meta.ino()),
            mtime: [meta.mtime() as u32, meta.mtime_nsec() as u32],
            ctime: [meta.ctime() as u32, meta.ctime_nsec() as u32],
            owner: [meta.uid(), meta.gid()],
            size: meta.size() as u32,
        })
    }

    #[cfg(not(unix))]
    fn of(_: &Metadata) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// A path as git stores it, below `root`.
pub fn under(root: &Path, path: &[u8]) -> PathBuf {
    root.join(os_path(path))
}

#[cfg(unix)]
pub fn os_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(not(unix))]
pub fn os_path(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Every folder that holds one of `paths`; the root is the empty path.
pub fn folders_of<'a>(paths: impl IntoIterator<Item = &'a [u8]>) -> BTreeSet<&'a [u8]> {
    let mut folders = BTreeSet::from([&[][..]]);
    for mut path in paths {
        while let Some(slash) = path.iter().rposition(|b| *b == b'/') {
            path = &path[..slash];
            if !folders.insert(path) {
                break;
            }
        }
    }
    folders
}

pub struct Index {
    bytes: Vec<u8>,
    /// Where each entry starts, and where its path is.
    entries: Vec<(usize, Range<usize>)>,
    /// The submodules that have a folder, as places in `entries`.
    submodules: Vec<usize>,
}

impl Index {
    /// Reads a SHA-1 index of version 2 or 3. `None` for everything the stat
    /// data alone cannot describe: conflicts, flagged entries, split or
    /// sparse indexes, fsmonitor data, and a checksum that does not fit.
    pub fn parse(bytes: Vec<u8>) -> Option<Self> {
        let body = bytes.len().checked_sub(CHECKSUM)?;
        if body < HEADER || &bytes[..4] != b"DIRC" {
            return None;
        }
        let version = u32_at(&bytes, 4)?;
        if !matches!(version, 2 | 3) || Sha1::digest(&bytes[..body])[..] != bytes[body..] {
            return None;
        }
        let mut entries = Vec::new();
        let mut at = HEADER;
        for _ in 0..u32_at(&bytes, 8)? {
            let flags = u16_at(&bytes[..body], at + FLAGS)?;
            if flags & (STAGE | ASSUME_VALID) != 0 {
                return None;
            }
            let mut name = at + ENTRY_FIXED;
            if flags & EXTENDED != 0 {
                if version < 3 || u16_at(&bytes[..body], name)? & SKIP_WORKTREE != 0 {
                    return None;
                }
                name += 2;
            }
            // A longer name than the flags can count ends at its NUL.
            let length = match flags & NAME_LENGTH {
                NAME_LENGTH => bytes.get(name..body)?.iter().position(|b| *b == 0)?,
                length => usize::from(length),
            };
            let end = name + length;
            if end >= body || bytes[end] != 0 {
                return None;
            }
            entries.push((at, name..end));
            // Padded with one to eight NULs to a multiple of eight.
            at += (end - at + 8) & !7;
        }
        while at < body {
            let name = bytes[..body].get(at..at + 4)?;
            // Git must understand an extension that starts in lower case.
            if !name[0].is_ascii_uppercase() || UNSAFE_EXTENSIONS.contains(&name) {
                return None;
            }
            at = at.checked_add(8 + u32_at(&bytes[..body], at + 4)? as usize)?;
        }
        (at == body).then_some(Self {
            bytes,
            entries,
            submodules: Vec::new(),
        })
    }

    /// Takes over the stat data of the files below `root`. `false` when they
    /// are not what the index lists: a file is missing or of another type, or
    /// two paths are one file. With `verify`, also when a file's time or size
    /// is not the recorded one. Only after that check does a clone get
    /// fresh times, as in a plain checkout.
    pub fn restat(&mut self, root: &Path, verify: bool) -> io::Result<bool> {
        self.submodules.clear();
        let mut seen = HashSet::with_capacity(self.entries.len());
        for (place, (at, path)) in self.entries.iter().enumerate() {
            let entry = &mut self.bytes[*at..path.end];
            let kind = Kind::of(u32_at(entry, MODE).unwrap_or_default());
            let file = under(root, &entry[path.start - at..]);
            let Some(mut stat) = Stat::read(&file)? else {
                // A submodule nobody checked out may lack its folder.
                if kind == Kind::Folder {
                    continue;
                }
                return Ok(false);
            };
            if stat.kind != kind {
                return Ok(false);
            }
            if kind == Kind::Folder {
                self.submodules.push(place);
            } else {
                let recorded = [u32_at(entry, 8), u32_at(entry, 12), u32_at(entry, 36)];
                let same = recorded == [stat.mtime[0], stat.mtime[1], stat.size].map(Some);
                if !seen.insert(stat.id) || (verify && !same) {
                    return Ok(false);
                }
                // Otherwise a build shared with another worktree can look
                // newer than its sources. Record the disk's own precision.
                if verify {
                    super::clone_dir::set_mtime(&file, None)?;
                    let Some(fresh) = Stat::read(&file)? else {
                        return Ok(false);
                    };
                    if (fresh.id, fresh.kind, fresh.size) != (stat.id, kind, stat.size) {
                        return Ok(false);
                    }
                    stat = fresh;
                }
            }
            for (field, value) in [
                (0, stat.ctime[0]),
                (4, stat.ctime[1]),
                (8, stat.mtime[0]),
                (12, stat.mtime[1]),
                (16, stat.id.0 as u32),
                (20, stat.id.1 as u32),
                (28, stat.owner[0]),
                (32, stat.owner[1]),
                (36, stat.size),
            ] {
                entry[field..field + 4].copy_from_slice(&value.to_be_bytes());
            }
        }
        let body = self.bytes.len() - CHECKSUM;
        let checksum = Sha1::digest(&self.bytes[..body]);
        self.bytes[body..].copy_from_slice(&checksum);
        Ok(true)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Every folder of the checkout, those of submodules included.
    pub fn folders(&self) -> BTreeSet<&[u8]> {
        let path = |(_, path): &(usize, Range<usize>)| &self.bytes[path.clone()];
        let mut folders = folders_of(self.entries.iter().map(path));
        folders.extend(self.submodules.iter().map(|at| path(&self.entries[*at])));
        folders
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at + 4)?;
    Some(u32::from_be_bytes(field.try_into().ok()?))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let field = bytes.get(at..at + 2)?;
    Some(u16::from_be_bytes(field.try_into().ok()?))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        git(dir.path(), &["config", "core.fsmonitor", "false"]);
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        // Longer than an entry's flags can count.
        let d = "d".repeat(200);
        let long = format!("{d}/{d}");
        fs::create_dir_all(dir.path().join(&long)).unwrap();
        fs::write(dir.path().join(&long).join("b.txt"), "b\n").unwrap();
        git(dir.path(), &["add", "."]);
        dir
    }

    fn index(repo: &Path) -> Option<Index> {
        Index::parse(fs::read(repo.join(".git/index")).unwrap())
    }

    #[test]
    fn git_trusts_a_copy_after_the_rewrite() {
        let repo = repo();
        let root = repo.path();
        // Replaced by an equal file of the same age, but another one.
        let time = fs::metadata(root.join("a.txt"))
            .unwrap()
            .modified()
            .unwrap();
        fs::write(root.join("copy"), "a\n").unwrap();
        fs::rename(root.join("copy"), root.join("a.txt")).unwrap();
        fs::File::open(root.join("a.txt"))
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert_eq!(git(root, &["diff-files", "--name-only"]), "a.txt\n");

        let mut index = index(root).unwrap();
        assert!(index.restat(root, true).unwrap());
        fs::write(root.join(".git/index"), index.bytes()).unwrap();
        assert_eq!(git(root, &["diff-files", "--name-only"]), "");
        assert_eq!(index.folders().len(), 3);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_clone_is_newer_than_a_build_shared_with_another_worktree() {
        use std::time::{Duration, SystemTime};
        let repo = repo();
        let root = repo.path();
        git(
            root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "base",
            ],
        );
        let file = root.join("a.txt");
        let modified = || file.metadata().unwrap().modified().unwrap();
        let build = SystemTime::now() - Duration::from_secs(60);
        fs::File::open(&file)
            .unwrap()
            .set_modified(build - Duration::from_secs(60))
            .unwrap();
        let mut index = index(root).unwrap();
        // A kept checkout, then the clone with the very same times.
        assert!(index.restat(root, false).unwrap());
        assert!(modified() < build);
        assert!(index.restat(root, true).unwrap());
        assert!(modified() > build);
        fs::write(root.join(".git/index"), index.bytes()).unwrap();
        assert_eq!(git(root, &["diff-files", "--name-only"]), "");
        assert_eq!(git(root, &["status", "--porcelain"]), "");
    }

    #[test]
    fn a_file_that_changed_or_went_is_noticed() {
        let repo = repo();
        let mut index = index(repo.path()).unwrap();
        fs::write(repo.path().join("a.txt"), "longer\n").unwrap();
        assert!(!index.restat(repo.path(), true).unwrap());
        fs::remove_file(repo.path().join("a.txt")).unwrap();
        assert!(!index.restat(repo.path(), false).unwrap());
    }

    #[test]
    fn an_index_it_cannot_vouch_for_is_refused() {
        let repo = repo();
        let root = repo.path();
        let mut damaged = fs::read(root.join(".git/index")).unwrap();
        damaged[20] ^= 1;
        assert!(Index::parse(damaged).is_none());
        assert!(Index::parse(Vec::new()).is_none());

        git(root, &["update-index", "--assume-unchanged", "a.txt"]);
        assert!(index(root).is_none());
        git(root, &["update-index", "--no-assume-unchanged", "a.txt"]);
        assert!(index(root).is_some());
        git(root, &["update-index", "--skip-worktree", "a.txt"]);
        assert!(index(root).is_none());
        git(root, &["update-index", "--no-skip-worktree", "a.txt"]);
        git(root, &["update-index", "--index-version", "4"]);
        assert!(index(root).is_none());
    }
}
