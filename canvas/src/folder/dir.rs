//! One folder on disk, read and written so that nothing in it leads outside:
//! no symbolic link is followed, only plain files are opened, and a file is
//! written whole or not at all.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::names::{Rel, is_file_name};
use crate::error::{Res, codes, disk, refuse};

/// What a file being written is called until it is whole.
const HALF: &str = ".half-";

/// How a file looked: enough to know that it wasn't touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    /// When it was written, in nanoseconds since 1970.
    pub time: i64,
}

#[derive(Debug, Clone)]
pub struct Dir {
    root: PathBuf,
}

fn stat_of(meta: &fs::Metadata) -> Stat {
    let time = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_nanos()).ok());
    Stat {
        size: meta.len(),
        time: time.unwrap_or_default(),
    }
}

fn missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Opens a file as it is, never what a link of that name points at. A pipe
/// somebody left there answers at once instead of waiting for a writer.
fn open(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    options.open(path)
}

impl Dir {
    /// `root` is trusted: it comes from the settings, or is a canvas's folder
    /// under it that [`Dir::folder`] found to be a real one.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where `rel` is, once every folder on the way is found to be a folder
    /// and no link. `None` when one of them isn't there.
    fn place(&self, rel: &Rel) -> Res<Option<PathBuf>> {
        let mut path = self.root.clone();
        let folder = rel.folder();
        for part in folder.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    return Err(refuse(
                        codes::FORBIDDEN,
                        format!("{folder} is a link or a file, not a folder"),
                    ));
                }
                Err(error) if missing(&error) => return Ok(None),
                Err(error) => return Err(disk(folder)(error)),
            }
        }
        path.push(rel.name());
        Ok(Some(path))
    }

    /// `None` when there is no plain file of that name.
    pub fn stat(&self, rel: &Rel) -> Res<Option<Stat>> {
        let Some(path) = self.place(rel)? else {
            return Ok(None);
        };
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => Ok(Some(stat_of(&meta))),
            Ok(_) => Ok(None),
            Err(error) if missing(&error) => Ok(None),
            Err(error) => Err(disk(rel.as_str())(error)),
        }
    }

    /// The bytes and how the file looked when they were read. `None` when
    /// there is no plain file of that name; `too_big` past `max`.
    pub fn read(&self, rel: &Rel, max: u64) -> Res<Option<(Vec<u8>, Stat)>> {
        let Some(path) = self.place(rel)? else {
            return Ok(None);
        };
        let file = match open(&path) {
            Ok(file) => file,
            Err(error) if missing(&error) => return Ok(None),
            // A link, under O_NOFOLLOW.
            #[cfg(unix)]
            Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::EMLINK)) => {
                return Ok(None);
            }
            Err(error) => return Err(disk(rel.as_str())(error)),
        };
        let meta = file.metadata().map_err(disk(rel.as_str()))?;
        if !meta.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len().min(max)).unwrap_or(0));
        // One byte more than it may have: the file can grow while it is read.
        file.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(disk(rel.as_str()))?;
        if bytes.len() as u64 > max {
            return Err(refuse(
                codes::TOO_BIG,
                format!("{rel} is over {max} bytes, the most it may have"),
            ));
        }
        Ok(Some((bytes, stat_of(&meta))))
    }

    /// Makes the folders on the way to `rel`, and refuses one that is a link.
    fn make_way(&self, rel: &Rel) -> Res<PathBuf> {
        if let Some(path) = self.place(rel)? {
            return Ok(path);
        }
        let mut path = self.root.clone();
        for part in rel.folder().split('/').filter(|part| !part.is_empty()) {
            path.push(part);
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(disk(rel.folder())(error)),
            }
        }
        self.place(rel)?
            .ok_or_else(|| refuse(codes::DISK, format!("{} went away", rel.folder())))
    }

    /// Writes the file whole: whoever reads it finds what was there or all of
    /// `bytes`, also after a crash.
    pub fn write(&self, rel: &Rel, bytes: &[u8]) -> Res<Stat> {
        let path = self.make_way(rel)?;
        let half = path.with_file_name(format!("{HALF}{}", uuid::Uuid::new_v4().simple()));
        let written = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&half)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&half, &path)?;
            // The name has to be on disk too. A file system that can't sync a
            // folder still renamed the file.
            if let Some(folder) = path.parent() {
                let _ = File::open(folder).and_then(|folder| folder.sync_all());
            }
            fs::symlink_metadata(&path)
        })();
        match written {
            Ok(meta) => Ok(stat_of(&meta)),
            Err(error) => {
                let _ = fs::remove_file(&half);
                Err(disk(rel.as_str())(error))
            }
        }
    }

    /// Whether it was there.
    pub fn remove(&self, rel: &Rel) -> Res<bool> {
        let Some(path) = self.place(rel)? else {
            return Ok(false);
        };
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if missing(&error) => Ok(false),
            Err(error) => Err(disk(rel.as_str())(error)),
        }
    }

    /// The plain files of a folder of this one, by name. What isn't one, or
    /// has a name no caller could ask for, isn't listed.
    pub fn files(&self, folder: &str) -> Res<Vec<(String, Stat)>> {
        let mut found = Vec::new();
        for (name, meta) in self.entries(folder)? {
            if meta.is_file() && is_file_name(&name) {
                found.push((name, stat_of(&meta)));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    /// The names of the real folders in a folder of this one.
    pub fn folders(&self, folder: &str) -> Res<Vec<String>> {
        let mut found: Vec<_> = self
            .entries(folder)?
            .into_iter()
            .filter(|(name, meta)| meta.is_dir() && is_file_name(name))
            .map(|(name, _)| name)
            .collect();
        found.sort();
        Ok(found)
    }

    fn entries(&self, folder: &str) -> Res<Vec<(String, fs::Metadata)>> {
        let path = match folder {
            "" => self.root.clone(),
            folder => {
                let inside = Rel::parse(folder)
                    .ok_or_else(|| refuse(codes::BAD_REQUEST, format!("{folder} is no folder")))?;
                match self.place(&inside)? {
                    Some(path) => path,
                    None => return Ok(Vec::new()),
                }
            }
        };
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(Vec::new()),
            Err(error) if missing(&error) => return Ok(Vec::new()),
            Err(error) => return Err(disk(folder)(error)),
        }
        let mut found = Vec::new();
        for entry in fs::read_dir(&path).map_err(disk(folder))? {
            // One that went away while the folder was read isn't there.
            let Ok(entry) = entry else { continue };
            // `DirEntry::metadata` doesn't follow a link.
            if let (Ok(name), Ok(meta)) = (entry.file_name().into_string(), entry.metadata()) {
                found.push((name, meta));
            }
        }
        Ok(found)
    }

    /// A real folder of this one, as a folder of its own.
    pub fn folder(&self, name: &str) -> Option<Dir> {
        let path = self.root.join(Rel::parse(name)?.as_str());
        fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_dir())
            .then(|| Dir::new(path))
    }

    /// Deletes a folder of this one with all that is in it. It goes away at
    /// once, by its name, and then file by file.
    pub fn remove_folder(&self, name: &str) -> Res<bool> {
        let Some(folder) = self.folder(name) else {
            return Ok(false);
        };
        let gone = self
            .root
            .join(format!("{HALF}{}", uuid::Uuid::new_v4().simple()));
        fs::rename(folder.root(), &gone).map_err(disk(name))?;
        // It doesn't follow links. What it couldn't delete goes with the next
        // sweep.
        let _ = fs::remove_dir_all(&gone);
        Ok(true)
    }

    /// Folders that were being deleted when something went wrong.
    pub fn sweep_folders(&self) -> Res<()> {
        for (name, meta) in self.entries("")? {
            if name.starts_with(HALF) && meta.is_dir() {
                let _ = fs::remove_dir_all(self.root.join(name));
            }
        }
        Ok(())
    }

    /// Files a crash left half written, older than `before` (nanoseconds
    /// since 1970).
    pub fn sweep_halves(&self, folder: &str, before: i64) -> Res<usize> {
        let mut swept = 0;
        for (name, meta) in self.entries(folder)? {
            if name.starts_with(HALF) && meta.is_file() && stat_of(&meta).time < before {
                let path = self.root.join(folder).join(name);
                swept += usize::from(fs::remove_file(path).is_ok());
            }
        }
        Ok(swept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(path: &str) -> Rel {
        Rel::parse(path).unwrap()
    }

    fn dir() -> (tempfile::TempDir, Dir) {
        let folder = tempfile::tempdir().unwrap();
        let dir = Dir::new(folder.path().to_path_buf());
        (folder, dir)
    }

    #[test]
    fn a_file_is_written_whole_and_read_back() {
        let (_folder, dir) = dir();
        let page = rel("boards/cart.html");
        assert_eq!(dir.stat(&page).unwrap(), None);
        let stat = dir.write(&page, b"one").unwrap();
        assert_eq!(
            dir.read(&page, 10).unwrap().unwrap(),
            (b"one".to_vec(), stat)
        );
        dir.write(&page, b"another").unwrap();
        assert_eq!(dir.read(&page, 10).unwrap().unwrap().0, b"another");
        assert_eq!(dir.files("boards").unwrap().len(), 1, "no half file stays");
        assert_eq!(dir.read(&page, 3).unwrap_err().code, codes::TOO_BIG);
        assert!(dir.remove(&page).unwrap());
        assert!(!dir.remove(&page).unwrap());
        assert_eq!(dir.read(&page, 10).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn no_link_is_followed_wherever_it_is() {
        use std::os::unix::fs::symlink;
        let (_outside, outside) = dir();
        outside.write(&rel("secret.html"), b"secret").unwrap();
        let (_folder, dir) = dir();
        dir.write(&rel("boards/cart.html"), b"cart").unwrap();
        // A file, a folder, and one that points nowhere.
        symlink(
            outside.root().join("secret.html"),
            dir.root().join("boards/leak.html"),
        )
        .unwrap();
        symlink(outside.root(), dir.root().join("assets")).unwrap();
        symlink("/nowhere", dir.root().join("boards/lost.html")).unwrap();
        for leak in ["boards/leak.html", "boards/lost.html"] {
            assert_eq!(dir.stat(&rel(leak)).unwrap(), None, "{leak}");
            assert_eq!(dir.read(&rel(leak), 100).unwrap(), None, "{leak}");
        }
        let through = rel("assets/secret.html");
        assert_eq!(dir.read(&through, 100).unwrap_err().code, codes::FORBIDDEN);
        assert_eq!(
            dir.write(&through, b"x").unwrap_err().code,
            codes::FORBIDDEN
        );
        assert_eq!(dir.remove(&through).unwrap_err().code, codes::FORBIDDEN);
        let names: Vec<_> = dir.files("boards").unwrap();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(dir.files("assets").unwrap().is_empty());
        assert!(dir.folder("assets").is_none());
        // Writing over a link puts a file in its place, and leaves what it
        // pointed at alone.
        dir.write(&rel("boards/leak.html"), b"mine").unwrap();
        assert_eq!(
            outside.read(&rel("secret.html"), 100).unwrap().unwrap().0,
            b"secret"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_holds_nobody() {
        let (_folder, dir) = dir();
        let path = std::ffi::CString::new(dir.root().join("pipe").to_str().unwrap()).unwrap();
        // SAFETY: a plain call with a string that ends in a zero.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        assert_eq!(dir.read(&rel("pipe"), 10).unwrap(), None);
        assert_eq!(dir.stat(&rel("pipe")).unwrap(), None);
    }

    #[test]
    fn what_a_crash_left_is_swept_and_never_listed() {
        let (_folder, dir) = dir();
        dir.write(&rel("boards/a.html"), b"a").unwrap();
        fs::write(dir.root().join("boards/.half-1"), b"ha").unwrap();
        assert_eq!(dir.files("boards").unwrap().len(), 1);
        assert_eq!(
            dir.sweep_halves("boards", 0).unwrap(),
            0,
            "it may be going on"
        );
        assert_eq!(dir.sweep_halves("boards", i64::MAX).unwrap(), 1);
        assert!(dir.files("boards").unwrap().len() == 1);
    }
}
