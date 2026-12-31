//! Moves finished `node_modules` folders into a worktree where somebody may be
//! working already: never over something that is there, into the folders
//! themselves rather than to wherever a name leads, and the top one last. With
//! that one the packages are whole.
//!
//! Nothing in the worktree is moved out or deleted again. When the way ends in
//! between, the next call finds in a note which folders came from here and
//! brings the rest.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::packages::is_unsupported;
use super::packages_fit::{Fit, MODULES, Stop, leave, read};

/// In the worktree's own git folder, until the packages are whole.
const NOTE: &str = "iii-packages.json";
const CHANGED: &str = "The folders of the worktree were changed meanwhile.";

/// A folder on a disk. Moving it changes none of this, and another one that
/// gets its number later was made at another time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Id {
    disk: u64,
    number: u64,
    /// Nanoseconds since epoch; 0 where the disk does not say.
    made: u64,
}

/// What was moved, or is about to be, from which packages.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Placed {
    packages: String,
    folders: Vec<(PathBuf, Id)>,
}

impl Placed {
    /// Empty without a note of these packages, and when it cannot be read or
    /// somebody else could have written it: what is in the worktree then counts
    /// as somebody else's.
    fn of(aside: &Path, packages: &str) -> Self {
        let text = is_own(&aside.join(NOTE)).then(|| read(aside, NOTE).ok().flatten());
        let text = text.flatten();
        let placed = text.and_then(|text| serde_json::from_slice::<Self>(&text).ok());
        let placed = placed.filter(|placed| placed.packages == packages);
        placed.unwrap_or_else(|| Self {
            packages: packages.to_string(),
            folders: Vec::new(),
        })
    }
}

/// Whether only this user can write the file.
fn is_own(file: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: it takes nothing and cannot fail.
        let me = unsafe { libc::geteuid() };
        let meta = file.symlink_metadata();
        meta.is_ok_and(|meta| meta.uid() == me && meta.mode() & 0o022 == 0)
    }
    #[cfg(not(unix))]
    file.is_file()
}

/// Makes a file nobody else can read or write.
fn write_own(file: &Path, text: &[u8]) -> io::Result<()> {
    let mut own = fs::File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut own, 0o600);
    own.write(true).create_new(true).open(file)?.write_all(text)
}

fn there_already<T>(worktree: &Path, folder: &Path) -> Result<T, Stop> {
    let place = worktree.join(folder).join(MODULES);
    leave(format!("{} is there already.", place.display()))
}

/// The folders that still need their `node_modules`, in the same order. One
/// that is there and did not come from here is a reason to leave all of it.
pub(super) fn missing(worktree: &Path, aside: &Path, fit: &Fit) -> Result<Vec<PathBuf>, Stop> {
    let placed = Placed::of(aside, &fit.packages);
    let mut missing = Vec::new();
    for folder in &fit.folders {
        let Ok(slot) = Slot::open(worktree, folder) else {
            return leave(CHANGED);
        };
        match slot.id() {
            Ok(None) => missing.push(folder.clone()),
            Ok(Some(id)) if placed.folders.contains(&(folder.clone(), id)) => {}
            _ => return there_already(worktree, folder),
        }
    }
    Ok(missing)
}

/// Moves each finished folder in `staging` to `node_modules` in its folder of
/// the worktree, in this order. The last one is the top one.
pub(super) fn move_in(
    worktree: &Path,
    aside: &Path,
    staging: &Path,
    fit: &Fit,
    finished: &[(PathBuf, PathBuf)],
) -> Result<(), Stop> {
    let mut placed = Placed::of(aside, &fit.packages);
    let mut slots = Vec::new();
    for (copied, folder) in finished {
        let Ok(slot) = Slot::open(worktree, folder) else {
            return leave(CHANGED);
        };
        slots.push(slot);
        placed.folders.push((folder.clone(), Id::at(copied)?));
    }
    // A rename replaces whatever has the name, a link too.
    let (fresh, note) = (staging.join(NOTE), aside.join(NOTE));
    write_own(
        &fresh,
        &serde_json::to_vec(&placed).map_err(io::Error::from)?,
    )?;
    fs::rename(&fresh, &note)?;
    for (done, (slot, (copied, folder))) in slots.iter().zip(finished).enumerate() {
        let last = done + 1 == finished.len();
        // With the top one the packages count as whole, so the others are
        // looked at again, those of an earlier call too.
        let put = || match last && missing(worktree, aside, fit)? != [folder.as_path()] {
            true => leave(CHANGED),
            false => match slot.put(copied) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    there_already(worktree, folder)
                }
                Err(e) if is_unsupported(&e) => {
                    leave("This disk cannot move the packages into place.")
                }
                moved => Ok(moved?),
            },
        };
        put().map_err(|stop| match stop {
            Stop::Leave(why) if done > 0 => Stop::Partly(done, why),
            stop => stop,
        })?;
    }
    // Whole now: nobody reads the note any more.
    let _ = fs::remove_file(note);
    Ok(())
}

impl Id {
    #[cfg(unix)]
    fn of(folder: &fs::File) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let meta = folder.metadata()?;
        let made = meta.created().ok();
        let made = made.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
        Ok(Self {
            disk: meta.dev(),
            number: meta.ino(),
            made: made.map_or(0, |since| since.as_nanos() as u64),
        })
    }

    #[cfg(unix)]
    fn at(folder: &Path) -> io::Result<Self> {
        Self::of(&fs::File::open(folder)?)
    }

    /// No other system can share data between files here, so nothing gets this
    /// far.
    #[cfg(not(unix))]
    fn at(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The place of a `node_modules`: its folder, held open. Whatever happens to
/// the names on the way there, a move ends in this folder.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct Slot(std::os::fd::OwnedFd);

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Slot {
    /// Goes down step by step and through no link.
    fn open(worktree: &Path, folder: &Path) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        let mut at = open_folder(libc::AT_FDCWD, worktree)?;
        for part in folder.components() {
            at = open_folder(at.as_raw_fd(), Path::new(part.as_os_str()))?;
        }
        Ok(Self(at))
    }

    /// The `node_modules` that is there. An error when it is no folder.
    fn id(&self) -> io::Result<Option<Id>> {
        use std::os::fd::AsRawFd;
        match open_folder(self.0.as_raw_fd(), Path::new(MODULES)) {
            Ok(folder) => Id::of(&fs::File::from(folder)).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Fails when something has the name already, an empty folder too.
    fn put(&self, copied: &Path) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let (name, new) = (c_name(copied)?, c_name(Path::new(MODULES))?);
        let (from, to) = (libc::AT_FDCWD, self.0.as_raw_fd());
        // SAFETY: two NUL-terminated names and a descriptor that outlive the
        // call. By number on Linux, as not every C library there has a function
        // for it.
        #[cfg(target_os = "linux")]
        let done = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                from,
                name.as_ptr(),
                to,
                new.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        // SAFETY: as above.
        #[cfg(target_os = "macos")]
        let done =
            unsafe { libc::renameatx_np(from, name.as_ptr(), to, new.as_ptr(), libc::RENAME_EXCL) };
        match done {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// The folder `name` in the open folder `at`; not a link to one.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn open_folder(at: libc::c_int, name: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let name = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a NUL-terminated name that outlives the call; the new descriptor
    // belongs to nobody else.
    unsafe {
        match libc::openat(at, name.as_ptr(), flags) {
            -1 => Err(io::Error::last_os_error()),
            fd => Ok(OwnedFd::from_raw_fd(fd)),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn c_name(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::CString::new(path.as_os_str().as_bytes())?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
struct Slot;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl Slot {
    fn open(_: &Path, _: &Path) -> io::Result<Self> {
        Ok(Self)
    }

    fn id(&self) -> io::Result<Option<Id>> {
        Ok(None)
    }

    fn put(&self, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    struct Try {
        _dir: tempfile::TempDir,
        worktree: PathBuf,
        aside: PathBuf,
        fit: Fit,
    }

    fn start() -> Try {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let (worktree, aside) = (top.join("worktree"), top.join("aside"));
        fs::create_dir_all(worktree.join("app")).unwrap();
        fs::create_dir(&aside).unwrap();
        let fit = Fit {
            packages: "these".into(),
            folders: vec!["app".into(), "".into()],
        };
        Try {
            _dir: dir,
            worktree,
            aside,
            fit,
        }
    }

    impl Try {
        fn missing(&self) -> Result<Vec<PathBuf>, Stop> {
            missing(&self.worktree, &self.aside, &self.fit)
        }

        fn go(&self) -> Result<(), Stop> {
            self.go_while(|| ())
        }

        /// Makes the missing folders and moves them in. `meanwhile` happens
        /// right before the moves.
        fn go_while(&self, meanwhile: impl FnOnce()) -> Result<(), Stop> {
            let staging = tempfile::tempdir_in(&self.aside).unwrap();
            let folders = self.missing()?.into_iter().enumerate();
            let finished: Vec<_> = folders
                .map(|(number, folder)| {
                    let copied = staging.path().join(number.to_string());
                    fs::create_dir_all(copied.join("package")).unwrap();
                    (copied, folder)
                })
                .collect();
            meanwhile();
            let staging = staging.path();
            move_in(&self.worktree, &self.aside, staging, &self.fit, &finished)
        }

        fn modules(&self, folder: &str) -> PathBuf {
            self.worktree.join(folder).join(MODULES)
        }

        /// The way ends between the two folders.
        fn stop_half_way(&self) {
            let stopped = self.go_while(|| fs::create_dir(self.modules("")).unwrap());
            assert!(
                matches!(stopped, Err(Stop::Partly(1, why)) if why.ends_with("is there already."))
            );
            fs::remove_dir(self.modules("")).unwrap();
            assert!(self.modules("app").join("package").exists());
        }
    }

    fn why<T: std::fmt::Debug>(result: Result<T, Stop>) -> String {
        match result.unwrap_err() {
            Stop::Leave(why) => why,
            stop => panic!("{stop:?}"),
        }
    }

    // Prevents: a worktree that never gets its packages, because the worker was
    // stopped between two folders.
    #[test]
    fn what_is_missing_comes_the_next_time() {
        let t = start();
        t.stop_half_way();
        fs::write(t.modules("app").join("mine"), "written meanwhile").unwrap();
        assert_eq!(t.missing().unwrap(), [PathBuf::new()]);
        t.go().unwrap();
        assert!(t.modules("").join("package").exists());
        assert!(t.modules("app").join("mine").exists());
        assert!(!t.aside.join(NOTE).exists());
    }

    #[test]
    fn what_did_not_come_from_here_stays_and_nothing_is_added() {
        // Made anew by somebody else in the same place.
        let t = start();
        t.stop_half_way();
        fs::remove_dir_all(t.modules("app")).unwrap();
        fs::create_dir(t.modules("app")).unwrap();
        assert!(why(t.go()).ends_with("is there already."));

        // From here, but from other packages.
        let mut t = start();
        t.stop_half_way();
        t.fit.packages = "others".into();
        assert!(why(t.go()).ends_with("is there already."));

        // From here, and the note is gone or broken.
        let t = start();
        t.stop_half_way();
        fs::write(t.aside.join(NOTE), "{").unwrap();
        assert!(why(t.go()).ends_with("is there already."));
        assert!(t.modules("app").join("package").exists());
        assert!(!t.modules("").exists());
    }

    // Prevents: packages that count as whole while a part of them is gone.
    #[test]
    fn what_came_earlier_has_to_be_there_still() {
        let t = start();
        t.stop_half_way();
        let stopped = t.go_while(|| fs::remove_dir_all(t.modules("app")).unwrap());
        assert_eq!(why(stopped), CHANGED);
        assert!(!t.modules("").exists());
        t.go().unwrap();
        assert!(t.modules("app").join("package").exists());
        assert!(t.modules("").join("package").exists());
    }

    #[test]
    fn a_note_others_could_have_written_counts_for_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let t = start();
        t.stop_half_way();
        let note = t.aside.join(NOTE);
        let mode = note.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::set_permissions(&note, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(why(t.go()).ends_with("is there already."));
    }

    #[test]
    fn only_folders_themselves_are_used() {
        let t = start();
        let elsewhere = t.worktree.with_file_name("elsewhere");
        fs::rename(t.worktree.join("app"), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, t.worktree.join("app")).unwrap();
        assert_eq!(why(t.go()), CHANGED);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

        // The note replaces a link of its name and does not write behind it.
        let t = start();
        let other = t.worktree.with_file_name("other");
        fs::write(&other, "text").unwrap();
        std::os::unix::fs::symlink(&other, t.aside.join(NOTE)).unwrap();
        t.go().unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "text");
    }
}
