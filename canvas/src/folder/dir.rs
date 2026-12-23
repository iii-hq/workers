//! One folder on disk, read and written so that nothing in it leads outside:
//! no symbolic link is followed, only plain files are opened, and a file is
//! written whole or not at all.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::names::{Rel, is_file_name};
use crate::error::{Res, codes, disk, refuse};
use crate::held::{HALF, Held, Kind, Look, missing};

/// How a file looked: enough to know that it wasn't touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    /// When it was written, in nanoseconds since 1970.
    pub time: i64,
}

impl From<Look> for Stat {
    fn from(look: Look) -> Self {
        Self {
            size: look.size,
            time: look.time,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Dir {
    root: PathBuf,
}

/// A file that has only to take its place. Dropped, nothing of it stays.
#[derive(Debug)]
pub struct Half {
    dir: Dir,
    rel: Rel,
    half: String,
    landed: bool,
}

impl Half {
    pub fn land(mut self) -> Res<Stat> {
        let landed = self.dir.made(&self.rel)?;
        let landed = landed.land(&self.half, self.rel.name(), true);
        self.landed = landed.is_ok();
        landed.map(Stat::from).map_err(disk(self.rel.as_str()))
    }
}

impl Drop for Half {
    fn drop(&mut self) {
        if !self.landed
            && let Ok(Some(folder)) = self.dir.way(self.rel.folder(), false)
        {
            let _ = folder.remove(&self.half);
        }
    }
}

impl Dir {
    /// `root` is trusted: it comes from the settings, or is a canvas's folder
    /// under it. It is no link itself.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Opens a folder of this one, `""` for this one. `None` when it isn't
    /// there; a link on the way is refused.
    fn way(&self, folder: &str, make: bool) -> Res<Option<Held>> {
        let root = match Held::at(&self.root) {
            Ok(root) => root,
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(disk(&self.root.display().to_string())(error)),
        };
        match folder {
            "" => Ok(Some(root)),
            folder => root.down(folder, make),
        }
    }

    /// `None` when there is no plain file of that name.
    pub fn stat(&self, rel: &Rel) -> Res<Option<Stat>> {
        let Some(folder) = self.way(rel.folder(), false)? else {
            return Ok(None);
        };
        match folder.look(rel.name()) {
            Ok(look) => Ok((look.kind == Kind::File).then(|| look.into())),
            Err(error) if missing(&error) => Ok(None),
            Err(error) => Err(disk(rel.as_str())(error)),
        }
    }

    /// The bytes and how the file looked when they were read. `None` when
    /// there is no plain file of that name; `too_big` past `max`.
    pub fn read(&self, rel: &Rel, max: u64) -> Res<Option<(Vec<u8>, Stat)>> {
        let Some(folder) = self.way(rel.folder(), false)? else {
            return Ok(None);
        };
        let Some((file, look)) = folder.file(rel.name()).map_err(disk(rel.as_str()))? else {
            return Ok(None);
        };
        let mut bytes = Vec::with_capacity(usize::try_from(look.size.min(max)).unwrap_or(0));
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
        Ok(Some((bytes, look.into())))
    }

    /// Writes the file whole: whoever reads it finds what was there or all of
    /// `bytes`, also after a crash. The folders on the way are made.
    pub fn write(&self, rel: &Rel, bytes: &[u8]) -> Res<Stat> {
        self.half(rel, bytes)?.land()
    }

    /// The file whole on the disk, and not in its place yet. A disk with no
    /// room says so here, while nothing has changed.
    pub fn half(&self, rel: &Rel, bytes: &[u8]) -> Res<Half> {
        let half = self.made(rel)?.half(bytes, true);
        Ok(Half {
            half: half.map_err(disk(rel.as_str()))?,
            dir: self.clone(),
            rel: rel.clone(),
            landed: false,
        })
    }

    /// The folder of a file, made if it isn't there.
    fn made(&self, rel: &Rel) -> Res<Held> {
        let folder = self.way(rel.folder(), true)?;
        folder.ok_or_else(|| refuse(codes::DISK, format!("{} went away", self.root.display())))
    }

    /// Whether it was there.
    pub fn remove(&self, rel: &Rel) -> Res<bool> {
        let Some(folder) = self.way(rel.folder(), false)? else {
            return Ok(false);
        };
        match folder.remove(rel.name()) {
            Ok(()) => Ok(true),
            Err(error) if missing(&error) => Ok(false),
            Err(error) => Err(disk(rel.as_str())(error)),
        }
    }

    /// The plain files of a folder of this one, by name. What isn't one, or
    /// has a name no caller could ask for, isn't listed.
    pub fn files(&self, folder: &str) -> Res<Vec<(String, Stat)>> {
        let mut found = Vec::new();
        for (name, look) in self.entries(folder)? {
            if look.kind == Kind::File && is_file_name(&name) {
                found.push((name, look.into()));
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
            .filter(|(name, look)| look.kind == Kind::Folder && is_file_name(name))
            .map(|(name, _)| name)
            .collect();
        found.sort();
        Ok(found)
    }

    /// A folder that is a link has nothing in it.
    fn entries(&self, folder: &str) -> Res<Vec<(String, Look)>> {
        if !folder.is_empty() && Rel::parse(folder).is_none() {
            return Err(refuse(codes::BAD_REQUEST, format!("{folder} is no folder")));
        }
        let held = match self.way(folder, false) {
            Ok(Some(held)) => held,
            Ok(None) => return Ok(Vec::new()),
            Err(refusal) if refusal.code == codes::FORBIDDEN => return Ok(Vec::new()),
            Err(refusal) => return Err(refusal),
        };
        let names = held.names().map_err(disk(folder))?;
        // One that went away while the folder was read isn't there.
        let look = |name: String| held.look(&name).ok().map(|look| (name, look));
        Ok(names.into_iter().filter_map(look).collect())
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
        for (name, look) in self.entries("")? {
            if name.starts_with(HALF) && look.kind == Kind::Folder {
                let _ = fs::remove_dir_all(self.root.join(name));
            }
        }
        Ok(())
    }

    /// Files a crash left half written, older than `before` (nanoseconds
    /// since 1970).
    pub fn sweep_halves(&self, folder: &str, before: i64) -> Res<usize> {
        let mut swept = 0;
        let halves = |(name, look): &(String, Look)| {
            name.starts_with(HALF) && look.kind == Kind::File && look.time < before
        };
        let mut left = self.entries(folder)?;
        left.retain(halves);
        if left.is_empty() {
            return Ok(0);
        }
        let held = self.way(folder, false)?;
        for (name, _) in left {
            swept += usize::from(held.as_ref().is_some_and(|held| held.remove(&name).is_ok()));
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
        let made = std::process::Command::new("mkfifo")
            .arg(dir.root().join("pipe"))
            .status();
        assert!(made.unwrap().success());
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
