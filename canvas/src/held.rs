//! A folder held open. What is read or written in it is in it, whatever
//! happens to the names on the disk meanwhile: each folder is opened from the
//! one that holds it, and no link is followed.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::{Res, bad, codes, disk, refuse};

/// What a file being written is called until it is whole, and what was in its
/// place until it is known whose it is.
pub const HALF: &str = ".half-";

/// Such a name, which nobody looks for. It says of which place it is.
pub fn half_of(place: &str) -> String {
    format!("{HALF}{}-{place}", uuid::Uuid::new_v4().simple())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A link, a pipe, a device.
    Other,
}

/// How something in a folder looks from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub kind: Kind,
    pub size: u64,
    /// When it was written, in nanoseconds since 1970.
    pub time: i64,
}

/// For the tests, right before each change to the disk.
macro_rules! step {
    () => {
        #[cfg(test)]
        crate::folder::moments::step()?;
    };
}

pub fn missing(error: &io::Error) -> bool {
    error.kind() == ErrorKind::NotFound
}

/// There is something of that name, and it isn't what was asked for: a link,
/// or a file where a folder should be.
fn is_other(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        use rustix::io::Errno;
        let is = |errno: Errno| error.raw_os_error() == Some(errno.raw_os_error());
        // FreeBSD and older Macs say the second of a link.
        is(Errno::LOOP) || is(Errno::MLINK) || is(Errno::NOTDIR)
    }
    #[cfg(not(unix))]
    {
        error.kind() == ErrorKind::NotADirectory
    }
}

#[cfg(unix)]
mod open {
    use std::os::fd::OwnedFd;

    use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags};
    use rustix::fs::{fstat, fsync, linkat, mkdirat, openat, renameat, statat, unlinkat};

    use super::*;

    const FOLDER: OFlags = OFlags::DIRECTORY
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);
    /// To go through a folder it is enough to be let through: it may be one
    /// this process can't list.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const THROUGH: OFlags = FOLDER.union(OFlags::PATH);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const THROUGH: OFlags = FOLDER;

    pub struct Held(OwnedFd);

    fn look(stat: &rustix::fs::Stat) -> Look {
        let kind = match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => Kind::File,
            FileType::Directory => Kind::Folder,
            _ => Kind::Other,
        };
        // Their types aren't the same everywhere.
        #[allow(clippy::unnecessary_cast)]
        let (seconds, rest) = (stat.st_mtime as i64, stat.st_mtime_nsec as i64);
        Look {
            kind,
            size: u64::try_from(stat.st_size).unwrap_or_default(),
            time: seconds
                .saturating_mul(1_000_000_000)
                .saturating_add(rest)
                .max(0),
        }
    }

    impl Held {
        /// The folder at a path that is trusted: only its last part may not be
        /// a link.
        pub fn at(path: &Path) -> io::Result<Self> {
            Ok(Self(openat(CWD, path, FOLDER, Mode::empty())?))
        }

        pub(super) fn top(path: &Path) -> io::Result<Self> {
            Ok(Self(openat(CWD, path, THROUGH, Mode::empty())?))
        }

        pub(super) fn through(&self, name: &OsStr) -> io::Result<Self> {
            Ok(Self(openat(&self.0, name, THROUGH, Mode::empty())?))
        }

        pub fn enter(&self, name: &OsStr) -> io::Result<Self> {
            Ok(Self(openat(&self.0, name, FOLDER, Mode::empty())?))
        }

        pub(super) fn make(&self, name: &OsStr) -> io::Result<()> {
            step!();
            match mkdirat(&self.0, name, Mode::from_raw_mode(0o777)) {
                Err(error) if error != rustix::io::Errno::EXIST => Err(error.into()),
                _ => Ok(()),
            }
        }

        pub fn look(&self, name: &str) -> io::Result<Look> {
            Ok(look(&statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?))
        }

        /// A pipe somebody left there answers at once instead of waiting for a
        /// writer.
        pub fn open(&self, name: &OsStr) -> io::Result<(File, Look)> {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let file = openat(&self.0, name, flags, Mode::empty())?;
            let look = look(&fstat(&file)?);
            Ok((file.into(), look))
        }

        pub(super) fn create(&self, name: &str) -> io::Result<File> {
            step!();
            let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
            Ok(openat(&self.0, name, flags, Mode::from_raw_mode(0o666))?.into())
        }

        pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            step!();
            Ok(renameat(&self.0, from, &self.0, to)?)
        }

        /// Each of the two takes the other's name, in one go.
        pub(super) fn swap(&self, a: &str, b: &str) -> io::Result<()> {
            step!();
            self.rename_as(a, b, true)
        }

        /// In one go, or not at all when there is something of that name.
        pub(super) fn rename_free(&self, from: &str, to: &str) -> io::Result<()> {
            step!();
            self.rename_as(from, to, false)
        }

        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        fn rename_as(&self, from: &str, to: &str, swaps: bool) -> io::Result<()> {
            use rustix::fs::{RenameFlags, renameat_with};
            let how = match swaps {
                true => RenameFlags::EXCHANGE,
                false => RenameFlags::NOREPLACE,
            };
            Ok(renameat_with(&self.0, from, &self.0, to, how)?)
        }

        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        fn rename_as(&self, _: &str, _: &str, _: bool) -> io::Result<()> {
            Err(ErrorKind::Unsupported.into())
        }

        /// A second name for a file.
        pub(super) fn link(&self, name: &str, other: &str) -> io::Result<()> {
            step!();
            Ok(linkat(&self.0, name, &self.0, other, AtFlags::empty())?)
        }

        pub fn remove(&self, name: &str) -> io::Result<()> {
            step!();
            Ok(unlinkat(&self.0, name, AtFlags::empty())?)
        }

        pub(super) fn sync(&self) {
            // A file system that can't sync a folder still renamed the file.
            let _ = self.enter(OsStr::new(".")).map(|own| fsync(&own.0));
        }

        pub fn names(&self) -> io::Result<Vec<String>> {
            let mut names = Vec::new();
            // One that is only gone through can't be read.
            let own = self.enter(OsStr::new("."))?;
            for entry in Dir::new(own.0)? {
                if let Ok(name) = entry?.file_name().to_str()
                    && name != "."
                    && name != ".."
                {
                    names.push(name.to_string());
                }
            }
            Ok(names)
        }
    }
}

/// Where a folder can't be held open this way, its names are checked right
/// before each use.
#[cfg(not(unix))]
mod open {
    use std::fs;

    use super::*;

    pub struct Held(PathBuf);

    fn look(meta: &fs::Metadata) -> Look {
        let time = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_nanos()).ok());
        Look {
            kind: match (meta.is_file(), meta.is_dir()) {
                (true, _) => Kind::File,
                (_, true) => Kind::Folder,
                _ => Kind::Other,
            },
            size: meta.len(),
            time: time.unwrap_or_default(),
        }
    }

    impl Held {
        pub fn at(path: &Path) -> io::Result<Self> {
            match fs::symlink_metadata(path)?.is_dir() {
                true => Ok(Self(path.to_path_buf())),
                false => Err(ErrorKind::NotADirectory.into()),
            }
        }

        pub(super) fn top(path: &Path) -> io::Result<Self> {
            Self::at(path)
        }

        pub(super) fn through(&self, name: &OsStr) -> io::Result<Self> {
            Self::at(&self.0.join(name))
        }

        pub fn enter(&self, name: &OsStr) -> io::Result<Self> {
            Self::at(&self.0.join(name))
        }

        pub(super) fn make(&self, name: &OsStr) -> io::Result<()> {
            step!();
            match fs::create_dir(self.0.join(name)) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
                _ => Ok(()),
            }
        }

        pub fn look(&self, name: &str) -> io::Result<Look> {
            fs::symlink_metadata(self.0.join(name)).map(|meta| look(&meta))
        }

        pub fn open(&self, name: &OsStr) -> io::Result<(File, Look)> {
            let path = self.0.join(name);
            if !fs::symlink_metadata(&path)?.is_file() {
                return Err(ErrorKind::NotADirectory.into());
            }
            let file = File::open(path)?;
            let look = look(&file.metadata()?);
            Ok((file, look))
        }

        pub(super) fn create(&self, name: &str) -> io::Result<File> {
            step!();
            File::create_new(self.0.join(name))
        }

        pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            step!();
            fs::rename(self.0.join(from), self.0.join(to))
        }

        pub(super) fn swap(&self, _: &str, _: &str) -> io::Result<()> {
            Err(ErrorKind::Unsupported.into())
        }

        pub(super) fn rename_free(&self, _: &str, _: &str) -> io::Result<()> {
            Err(ErrorKind::Unsupported.into())
        }

        pub(super) fn link(&self, name: &str, other: &str) -> io::Result<()> {
            step!();
            fs::hard_link(self.0.join(name), self.0.join(other))
        }

        pub fn remove(&self, name: &str) -> io::Result<()> {
            step!();
            fs::remove_file(self.0.join(name))
        }

        pub(super) fn sync(&self) {}

        pub fn names(&self) -> io::Result<Vec<String>> {
            let names = fs::read_dir(&self.0)?
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok());
            Ok(names.collect())
        }
    }
}

pub use open::Held;

impl Held {
    /// The folder at a full path, reached from the root of the disk one folder
    /// at a time. `None` when it isn't there; with `make` it is made.
    pub fn walk(path: &Path, make: bool) -> Res<Option<Self>> {
        let mut top = PathBuf::new();
        let mut parts = path.components().peekable();
        while let Some(part @ (Component::Prefix(_) | Component::RootDir)) = parts.peek() {
            top.push(part);
            parts.next();
        }
        if top.as_os_str().is_empty() {
            return Err(bad("this is no full path"));
        }
        let mut held = Self::top(&top).map_err(disk(&top.display().to_string()))?;
        let mut so_far = top;
        for part in parts {
            let Component::Normal(name) = part else {
                return Err(bad("a path can't have .. in it"));
            };
            so_far.push(name);
            match held.next(name, make, Self::through) {
                Ok(Some(next)) => held = next,
                Ok(None) => return Ok(None),
                Err(error) => return Err(stuck(&so_far.display().to_string(), error)),
            }
        }
        Ok(Some(held))
    }

    /// A folder somewhere under this one, by its names with `/` between them.
    pub fn down(&self, folder: &str, make: bool) -> Res<Option<Self>> {
        let mut held: Option<Self> = None;
        let mut parts = folder.split('/').filter(|part| !part.is_empty()).peekable();
        if parts.peek().is_none() {
            return self.enter(OsStr::new(".")).map(Some).map_err(disk("."));
        }
        for part in parts {
            let from = held.as_ref().unwrap_or(self);
            match from.next(OsStr::new(part), make, Self::enter) {
                Ok(Some(next)) => held = Some(next),
                Ok(None) => return Ok(None),
                Err(error) => return Err(stuck(folder, error)),
            }
        }
        Ok(held)
    }

    fn next(
        &self,
        name: &OsStr,
        make: bool,
        open: fn(&Self, &OsStr) -> io::Result<Self>,
    ) -> io::Result<Option<Self>> {
        match open(self, name) {
            Err(error) if missing(&error) && make => {
                self.make(name)?;
                open(self, name).map(Some)
            }
            Err(error) if missing(&error) => Ok(None),
            other => other.map(Some),
        }
    }

    /// The plain file of that name. `None` when there is none, or it is
    /// something else, such as a link.
    pub fn file(&self, name: &str) -> io::Result<Option<(File, Look)>> {
        match self.open(OsStr::new(name)) {
            Ok((file, look)) if look.kind == Kind::File => Ok(Some((file, look))),
            Ok(_) => Ok(None),
            Err(error) if missing(&error) || is_other(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Writes a file whole: whoever reads it finds what was there or all of
    /// `bytes`. A link of that name gives its place, and what it leads to
    /// stays as it was. With `safely`, also after a crash.
    pub fn put(&self, name: &str, bytes: &[u8], safely: bool) -> io::Result<Look> {
        let half = self.half(name, bytes, safely)?;
        self.land(&half, name, safely)
    }

    /// Moves a folder from elsewhere on this disk into the one at `path`, in one
    /// step.
    pub fn adopt(path: &Path, folder: &Path, name: &str) -> io::Result<()> {
        step!();
        std::fs::rename(folder, path.join(name))?;
        Self::at(path)?.sync();
        Ok(())
    }

    /// The first part of it, which takes the room and the time: all of
    /// `bytes`, under a name nobody looks for.
    pub fn half(&self, name: &str, bytes: &[u8], safely: bool) -> io::Result<String> {
        let half = half_of(name);
        let written = self.create(&half).and_then(|mut file| {
            file.write_all(bytes)?;
            if safely { file.sync_all() } else { Ok(()) }
        });
        match written {
            Ok(()) => Ok(half),
            Err(error) => {
                let _ = self.remove(&half);
                Err(error)
            }
        }
    }

    /// The second: it takes its place.
    pub fn land(&self, half: &str, name: &str, safely: bool) -> io::Result<Look> {
        if let Err(error) = self.rename(half, name) {
            let _ = self.remove(half);
            return Err(error);
        }
        if safely {
            self.sync();
        }
        self.look(name)
    }
}

impl Held {
    /// As [`Held::land`], and the file that was in the place isn't gone: it
    /// has the name `half` had. `false` when there was none.
    pub fn trade(&self, half: &str, name: &str) -> io::Result<bool> {
        let traded = match self.look(name) {
            // No file takes a folder's place.
            Ok(look) if look.kind != Kind::Folder => match self.swap_files(half, name) {
                // It went away right now, or this disk can't swap.
                Err(error) if error.kind() != ErrorKind::IsADirectory => {
                    self.trade_by_link(half, name)
                }
                swapped => swapped.map(|()| true),
            },
            _ => self.rename(half, name).map(|()| false),
        };
        self.sync();
        traded
    }

    /// Another name for a file or a folder, never over what has it already:
    /// then it is `AlreadyExists`.
    pub fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        match self.rename_free(from, to) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists && !missing(&error) => {
                self.rename_new_by_link(from, to)
            }
            done => done,
        }
    }

    /// For disks that can't in one step. A folder has no second name: what
    /// takes the name after it was looked at is no file, or keeps it.
    fn rename_new_by_link(&self, from: &str, to: &str) -> io::Result<()> {
        if self.look(from)?.kind != Kind::Folder {
            self.link(from, to)?;
            return self.remove(from);
        }
        match self.look(to) {
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(error) if missing(&error) => self.rename(from, to),
            Err(error) => Err(error),
        }
    }

    /// In one step. A folder somebody put there since it was looked at goes
    /// back to its place.
    fn swap_files(&self, half: &str, name: &str) -> io::Result<()> {
        self.swap(half, name)?;
        match self.look(half) {
            Ok(was) if was.kind == Kind::Folder => {
                self.swap(half, name)?;
                Err(ErrorKind::IsADirectory.into())
            }
            _ => Ok(()),
        }
    }

    /// In two steps, for disks that can't in one: who saves between the two is
    /// written over. So is who saved before them on a disk that gives a file no
    /// second name either.
    fn trade_by_link(&self, half: &str, name: &str) -> io::Result<bool> {
        let aside = half_of(name);
        let had = self.link(name, &aside).is_ok();
        let landed = self.rename(half, name);
        match (had, landed) {
            (true, Ok(())) => self.rename(&aside, half).map(|()| true),
            (true, Err(error)) => {
                let _ = self.remove(&aside);
                Err(error)
            }
            (false, landed) => landed.map(|()| false),
        }
    }
}

fn stuck(place: &str, error: io::Error) -> crate::error::Refusal {
    match is_other(&error) {
        true => refuse(
            codes::FORBIDDEN,
            format!("{place} is a link or a file, not a folder: no link is followed"),
        ),
        false => disk(place)(error),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Read;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn no_link_is_followed_on_the_way() {
        let disk = tempfile::tempdir().unwrap();
        let disk = disk.path().canonicalize().unwrap();
        let there = disk.join("a/b");
        assert!(Held::walk(&there, false).unwrap().is_none());
        assert!(!disk.join("a").exists(), "looking makes nothing");
        let held = Held::walk(&there, true).unwrap().unwrap();
        held.put("x", b"1", false).unwrap();
        assert_eq!(std::fs::read(there.join("x")).unwrap(), b"1");
        symlink(&there, disk.join("link")).unwrap();
        for through in ["link", "link/c"] {
            let refused = Held::walk(&disk.join(through), true).err().unwrap();
            assert_eq!(refused.code, codes::FORBIDDEN);
        }
        assert!(Held::walk(Path::new("a/b"), false).is_err());
        assert!(Held::walk(&disk.join("a/../a"), false).is_err());
    }

    #[test]
    fn what_was_in_the_place_is_in_hand() {
        let disk = tempfile::tempdir().unwrap();
        let held = Held::at(disk.path()).unwrap();
        let read = |name: &str| std::fs::read_to_string(disk.path().join(name)).unwrap();
        for trade in [Held::trade, Held::trade_by_link] {
            let _ = held.remove("page");
            let first = held.half("page", b"one", true).unwrap();
            assert!(!trade(&held, &first, "page").unwrap(), "there was none");
            let second = held.half("page", b"two", true).unwrap();
            assert!(trade(&held, &second, "page").unwrap());
            assert_eq!((read("page"), read(&second)), ("two".into(), "one".into()));
            held.remove(&second).unwrap();
            assert_eq!(held.names().unwrap(), ["page"]);
        }
        std::fs::create_dir(disk.path().join("folder")).unwrap();
        let half = held.half("folder", b"one", true).unwrap();
        // Also when it wasn't one a moment ago.
        for trade in [
            |held: &Held, half: &str| held.trade(half, "folder").map(drop),
            |held: &Held, half: &str| held.swap_files(half, "folder"),
        ] {
            assert!(trade(&held, &half).is_err());
            assert_eq!(read(&half), "one");
        }
        assert!(disk.path().join("folder").is_dir());
    }

    #[test]
    fn a_new_name_is_never_one_that_is_taken() {
        let disk = tempfile::tempdir().unwrap();
        let held = Held::at(disk.path()).unwrap();
        let place = |name: &str| disk.path().join(name);
        for rename in [Held::rename_new, Held::rename_new_by_link] {
            std::fs::write(place("file"), "file").unwrap();
            std::fs::create_dir(place("folder")).unwrap();
            std::fs::write(place("folder/notes"), "notes").unwrap();
            std::fs::write(place("taken"), "theirs").unwrap();
            std::fs::create_dir(place("taken too")).unwrap();
            for from in ["file", "folder"] {
                for to in ["taken", "taken too"] {
                    let refused = rename(&held, from, to).unwrap_err();
                    assert_eq!(refused.kind(), ErrorKind::AlreadyExists, "{from} {to}");
                }
            }
            assert_eq!(std::fs::read(place("taken")).unwrap(), b"theirs");
            rename(&held, "file", "free").unwrap();
            rename(&held, "folder", "free too").unwrap();
            assert_eq!(std::fs::read(place("free")).unwrap(), b"file");
            assert_eq!(std::fs::read(place("free too/notes")).unwrap(), b"notes");
            assert!(!place("file").exists() && !place("folder").exists());
            for name in ["free", "taken"] {
                std::fs::remove_file(place(name)).unwrap();
            }
            for name in ["free too", "taken too"] {
                std::fs::remove_dir_all(place(name)).unwrap();
            }
        }
    }

    #[test]
    fn what_was_opened_is_what_is_written_in() {
        let disk = tempfile::tempdir().unwrap();
        let disk = disk.path().canonicalize().unwrap();
        let held = Held::walk(&disk.join("shop"), true).unwrap().unwrap();
        // Somebody swaps the folder for a link right after it was opened.
        std::fs::create_dir(disk.join("home")).unwrap();
        std::fs::rename(disk.join("shop"), disk.join("moved")).unwrap();
        symlink(disk.join("home"), disk.join("shop")).unwrap();
        held.put("page.html", b"x", true).unwrap();
        assert!(disk.join("moved/page.html").exists());
        assert!(!disk.join("home/page.html").exists());
        // A file of that name that is a link is replaced, not written through.
        std::fs::write(disk.join("home/key"), b"key").unwrap();
        symlink(disk.join("home/key"), disk.join("moved/key.html")).unwrap();
        assert!(held.file("key.html").unwrap().is_none());
        held.put("key.html", b"page", false).unwrap();
        assert_eq!(std::fs::read(disk.join("home/key")).unwrap(), b"key");
        let (mut file, look) = held.file("key.html").unwrap().unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!((text.as_str(), look.size), ("page", 4));
        assert!(held.names().unwrap().iter().all(|n| !n.starts_with(HALF)));
    }
}
