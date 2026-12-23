//! One folder on disk, read and written so that nothing in it leads outside:
//! no symbolic link is followed, only plain files are opened, and a file is
//! written whole or not at all.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// What somebody saved in a place between the moment it was read and the one
/// it was written over. It has no other name on the disk.
#[derive(Debug)]
pub struct Theirs {
    pub bytes: Vec<u8>,
    held: Half,
}

/// How long somebody who writes a file in its place is waited for.
const SETTLES: u32 = 10;
const BETWEEN: Duration = Duration::from_millis(20);

/// Whether a file was written to less than that ago.
fn is_fresh(look: &Look) -> bool {
    let ago = SystemTime::now()
        .duration_since(UNIX_EPOCH + Duration::from_nanos(look.time.unsigned_abs()));
    ago.is_ok_and(|ago| ago < BETWEEN)
}

impl Half {
    /// Takes its place over the file whose sha256 is `seen`, or over none.
    /// Anything else that was there is given back.
    pub fn over(self, seen: Option<&str>) -> Res<Option<Theirs>> {
        self.trade(seen, true)
    }

    fn trade(self, seen: Option<&str>, waits: bool) -> Res<Option<Theirs>> {
        let folder = self.dir.made(&self.rel)?;
        // From here on its name is the one of what was there, and that goes
        // when this is dropped.
        let there = folder.trade(&self.half, self.rel.name());
        if !there.map_err(disk(self.rel.as_str()))? {
            return Ok(None);
        }
        self.theirs(seen, waits)
    }

    /// What is in hand under this name, if it isn't `seen`. A link, or more
    /// than a canvas can show, could be no screen.
    fn theirs(self, seen: Option<&str>, waits: bool) -> Res<Option<Theirs>> {
        let is_seen = |bytes: &[u8]| seen == Some(super::objects::sha256(bytes).as_str());
        let mut found = self.in_hand()?;
        // What was seen may have been half of what somebody is writing now.
        if waits
            && found
                .as_ref()
                .is_some_and(|(bytes, look)| is_seen(bytes) && is_fresh(look))
        {
            std::thread::sleep(BETWEEN);
            found = self.in_hand()?;
        }
        let theirs = found.filter(|(bytes, _)| !is_seen(bytes));
        Ok(theirs.map(|(bytes, _)| Theirs { bytes, held: self }))
    }

    fn in_hand(&self) -> Res<Option<(Vec<u8>, Look)>> {
        let folder = self.dir.way(self.rel.folder(), false)?;
        let read = folder.map(|folder| whole(&folder, &self.half, super::MAX_FILE));
        Ok(read.and_then(|read| read.ok().flatten()))
    }
}

/// All the bytes of a file, or an error past `max`.
fn whole(folder: &Held, name: &str, max: u64) -> io::Result<Option<(Vec<u8>, Look)>> {
    let Some((file, look)) = folder.file(name)? else {
        return Ok(None);
    };
    let mut bytes = Vec::with_capacity(usize::try_from(look.size.min(max)).unwrap_or(0));
    // One byte more than it may have: the file can grow while it is read.
    file.take(max + 1).read_to_end(&mut bytes)?;
    match bytes.len() as u64 > max {
        true => Err(io::ErrorKind::FileTooLarge.into()),
        false => Ok(Some((bytes, look))),
    }
}

impl Theirs {
    /// Its bytes, once whoever was in the middle of saving it is done.
    pub fn whole(&self) -> Res<Vec<u8>> {
        let mut last = self.bytes.clone();
        for _ in 0..SETTLES {
            std::thread::sleep(BETWEEN);
            match self.held.in_hand()? {
                Some((now, _)) if now != last => last = now,
                _ => break,
            }
        }
        Ok(last)
    }

    /// It gets its place back from `ours`, unless somebody saved something
    /// newer there: then that one stays. What was given up is returned.
    pub fn back(self, ours: &str) -> Res<Vec<Vec<u8>>> {
        let mut older = Vec::new();
        let (mut theirs, mut over) = (self, ours.to_string());
        loop {
            let own = super::objects::sha256(&theirs.bytes);
            let Some(newer) = theirs.held.trade(Some(&over), false)? else {
                return Ok(older);
            };
            older.push(theirs.bytes);
            (theirs, over) = (newer, own);
        }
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
        match whole(&folder, rel.name(), max) {
            Ok(found) => Ok(found.map(|(bytes, look)| (bytes, look.into()))),
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => Err(refuse(
                codes::TOO_BIG,
                format!("{rel} is over {max} bytes, the most it may have"),
            )),
            Err(error) => Err(disk(rel.as_str())(error)),
        }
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

    /// Takes a file away, the one whose sha256 is `seen`. Anything else that
    /// was there is given back.
    pub fn take(&self, rel: &Rel, seen: Option<&str>) -> Res<Option<Theirs>> {
        let Some(folder) = self.way(rel.folder(), false)? else {
            return Ok(None);
        };
        let half = format!("{HALF}{}", uuid::Uuid::new_v4().simple());
        match folder.rename(rel.name(), &half) {
            Ok(()) => {}
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(disk(rel.as_str())(error)),
        }
        let gone = Half {
            dir: self.clone(),
            rel: rel.clone(),
            half,
            landed: false,
        };
        gone.theirs(seen, true)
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

    #[test]
    fn what_somebody_saved_meanwhile_is_given_back() {
        let (_folder, dir) = dir();
        let page = rel("boards/cart.html");
        let sha = super::super::objects::sha256;
        let now = || dir.read(&page, 100).unwrap().unwrap().0;
        let over = |bytes: &[u8], seen: Option<&str>| {
            let half = dir.half(&page, bytes).unwrap();
            half.over(seen).unwrap()
        };
        assert!(over(b"one", None).is_none());
        assert!(over(b"two", Some(&sha(b"one"))).is_none());
        // Somebody saves it.
        dir.write(&page, b"theirs").unwrap();
        let theirs = over(b"three", Some(&sha(b"two"))).unwrap();
        assert_eq!(
            (now(), &theirs.bytes[..]),
            (b"three".to_vec(), &b"theirs"[..])
        );
        assert!(theirs.back(&sha(b"three")).unwrap().is_empty());
        assert_eq!(now(), b"theirs");
        // And again before they get it back: what they saved last stays.
        let theirs = over(b"four", Some(&sha(b"two"))).unwrap();
        dir.write(&page, b"theirs, newer").unwrap();
        assert_eq!(theirs.back(&sha(b"four")).unwrap(), [b"theirs"]);
        assert_eq!(now(), b"theirs, newer");
        let taken = dir.take(&page, Some(&sha(b"theirs"))).unwrap().unwrap();
        assert_eq!(taken.bytes, b"theirs, newer");
        drop(taken);
        assert!(dir.take(&page, None).unwrap().is_none(), "it is gone");
        assert!(dir.entries("boards").unwrap().is_empty(), "nothing is left");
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
