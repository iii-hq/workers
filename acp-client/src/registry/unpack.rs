//! Unpacks a downloaded program into a folder of its own, so that nothing of
//! it lands outside that folder, now or through a link later.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How a download is packed, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    TarGz,
    TarBz2,
    Zip,
    /// The program itself.
    Bare,
}

impl Form {
    /// None for one iii can't unpack.
    pub(super) fn of(address: &str) -> Option<Self> {
        let path = address.split(['?', '#']).next().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        let name = name.to_ascii_lowercase();
        let ends = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
        if ends(&[".tar.gz", ".tgz"]) {
            Some(Self::TarGz)
        } else if ends(&[".tar.bz2", ".tbz2"]) {
            Some(Self::TarBz2)
        } else if ends(&[".zip"]) {
            Some(Self::Zip)
        } else if ends(&[
            ".7z", ".bz2", ".deb", ".dmg", ".gz", ".msi", ".pkg", ".rar", ".rpm", ".tar", ".xz",
            ".zst",
        ]) {
            None
        } else {
            Some(Self::Bare)
        }
    }
}

/// How much an archive may bring, so that a small one can't fill the disk.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) bytes: u64,
    pub(super) entries: usize,
    pub(super) time: Duration,
}

/// Set when nobody waits for an unpacking any more.
pub(super) type GivenUp = Arc<AtomicBool>;

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 4 << 30,
            entries: 100_000,
            time: Duration::from_secs(10 * 60),
        }
    }
}

type Done<T = ()> = Result<T, String>;

/// Unpacks `archive` into `root`, a new and empty folder, and makes all of it
/// read-only. `command` is the program inside, its folders separated by `/`.
pub(super) fn unpack(
    archive: &Path,
    form: Form,
    root: &Path,
    command: &str,
    limits: Limits,
    given_up: &AtomicBool,
) -> Done {
    let mut into = Into {
        root,
        bytes: limits.bytes,
        entries: limits.entries,
        until: Instant::now() + limits.time,
        given_up,
        links: Vec::new(),
        copies: Vec::new(),
    };
    let file = File::open(archive).map_err(|e| failed("open the download", &e))?;
    match form {
        Form::TarGz => into.tar(flate2::read::MultiGzDecoder::new(file))?,
        Form::TarBz2 => into.tar(bzip2::read::MultiBzDecoder::new(file))?,
        Form::Zip => into.zip(file)?,
        Form::Bare => into.file(&within(Path::new(command))?, true, file)?,
    }
    into.finish()?;
    complete(root, Some(command))
}

/// Makes all of `root` read-only once the program `command` is there. It may
/// be a link, but not one that leads out. A library has none.
pub(super) fn complete(root: &Path, command: Option<&str>) -> Done {
    let program = command.map(|command| program(root, command)).transpose()?;
    close(root, program.as_deref()).map_err(|e| failed("close the folder", &e))
}

fn program(root: &Path, command: &str) -> Result<PathBuf, String> {
    let program = root.join(within(Path::new(command))?);
    let real = program.canonicalize();
    let real = real.map_err(|_| "The download doesn't hold the program it should.".to_string())?;
    let root_real = root
        .canonicalize()
        .map_err(|e| failed("read the folder", &e))?;
    if !real.starts_with(&root_real) || !real.is_file() {
        return Err("The download doesn't hold the program it should.".into());
    }
    Ok(real)
}

struct Into<'a> {
    root: &'a Path,
    bytes: u64,
    entries: usize,
    until: Instant,
    given_up: &'a AtomicBool,
    /// Made last, so that no file is ever written through one.
    links: Vec<(PathBuf, PathBuf)>,
    /// Hard links, which become copies: where to, and of which file.
    copies: Vec<(PathBuf, PathBuf)>,
}

impl Into<'_> {
    fn tar(&mut self, stream: impl Read) -> Done {
        // Names and headers count too: they are read into memory.
        let stream = stream.take(self.bytes.saturating_add(self.bytes / 8));
        let mut archive = tar::Archive::new(stream);
        let entries = archive.entries().map_err(|e| unreadable(&e))?;
        for entry in entries {
            let entry = entry.map_err(|e| unreadable(&e))?;
            self.count()?;
            let kind = entry.header().entry_type();
            if kind.is_pax_global_extensions() {
                continue;
            }
            let at = within(&entry.path().map_err(|e| unreadable(&e))?)?;
            let target = entry.link_name().map_err(|e| unreadable(&e))?;
            let target = target.map(|target| target.into_owned());
            if kind.is_dir() {
                self.folder(&at)?;
            } else if kind.is_file() || kind.is_contiguous() {
                let runs = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
                self.file(&at, runs, entry)?;
            } else if kind.is_symlink() {
                self.link(at, target)?;
            } else if kind.is_hard_link() {
                let of = target.ok_or("The download holds a link to nowhere.")?;
                self.copies.push((at, within(&of)?));
            } else {
                return Err("The download holds something that is no file, folder or link.".into());
            }
        }
        Ok(())
    }

    fn zip(&mut self, file: File) -> Done {
        let mut archive = zip::ZipArchive::new(file).map_err(|e| unreadable(&e))?;
        for index in 0..archive.len() {
            self.count()?;
            let mut entry = archive.by_index(index).map_err(|e| unreadable(&e))?;
            let name = entry.name().map_err(|e| unreadable(&e))?.into_owned();
            // Written on Windows, a name can have its separators too.
            let at = within(Path::new(&name.replace('\\', "/")))?;
            let mode = entry.unix_mode();
            if entry.is_dir() || name.ends_with('\\') {
                self.folder(&at)?;
            } else if entry.is_symlink() {
                let mut target = String::new();
                let read = (&mut entry).take(4_096).read_to_string(&mut target);
                read.map_err(|e| unreadable(&e))?;
                self.link(at, Some(target.into()))?;
            } else {
                self.file(&at, mode.is_some_and(|mode| mode & 0o111 != 0), &mut entry)?;
            }
        }
        Ok(())
    }

    /// Remembers a link whose target can't lead out of the folder.
    fn link(&mut self, at: PathBuf, target: Option<PathBuf>) -> Done {
        let target = target.ok_or("The download holds a link to nowhere.")?;
        if leads_out(&at, &target) {
            return Err("The download holds a link that could lead out of its folder.".into());
        }
        self.links.push((at, target));
        Ok(())
    }

    fn count(&mut self) -> Done {
        let left = self.entries.checked_sub(1);
        self.entries = left.ok_or("The download holds too many files.")?;
        self.in_time()
    }

    fn in_time(&self) -> Done {
        if self.given_up.load(Ordering::Relaxed) {
            return Err("The install was ended.".into());
        }
        match Instant::now() < self.until {
            true => Ok(()),
            false => Err("Unpacking the download took too long.".into()),
        }
    }

    fn folder(&self, at: &Path) -> Done {
        fs::create_dir_all(self.root.join(at)).map_err(|e| failed("make a folder", &e))
    }

    fn file(&mut self, at: &Path, runs: bool, mut from: impl Read) -> Done {
        if at.as_os_str().is_empty() {
            return Err("The download holds a file with no name.".into());
        }
        self.folder(at.parent().unwrap_or(Path::new("")))?;
        // Never over another one: two entries of one name are refused.
        let mut new = OpenOptions::new();
        new.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            new.mode(if runs { 0o700 } else { 0o600 });
        }
        #[cfg(not(unix))]
        let _ = runs;
        let mut to = new
            .open(self.root.join(at))
            .map_err(|e| failed("write a file", &e))?;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            self.in_time()?;
            let read = from.read(&mut buffer).map_err(|e| unreadable(&e))?;
            if read == 0 {
                return Ok(());
            }
            let left = self.bytes.checked_sub(read as u64);
            self.bytes = left.ok_or("The download is far bigger unpacked than it may be.")?;
            to.write_all(&buffer[..read])
                .map_err(|e| failed("write a file", &e))?;
        }
    }

    fn finish(&mut self) -> Done {
        for (at, of) in std::mem::take(&mut self.copies) {
            let of = self.root.join(of);
            let about = of.symlink_metadata();
            let about = about.map_err(|_| "The download holds a link to nowhere.".to_string())?;
            if !about.is_file() {
                return Err("The download holds a hard link to something that is no file.".into());
            }
            let from = File::open(&of).map_err(|e| failed("read a file", &e))?;
            self.file(&at, runs(&about), from)?;
        }
        // The folders of all links before the first link: else one could be
        // made through another link, and lie elsewhere than its name says.
        let links = std::mem::take(&mut self.links);
        for (at, _) in &links {
            self.folder(at.parent().unwrap_or(Path::new("")))?;
        }
        for (at, target) in links {
            link(&target, &self.root.join(&at)).map_err(|e| failed("make a link", &e))?;
        }
        Ok(())
    }
}

/// `path` as one inside the folder: only names, one after another.
fn within(path: &Path) -> Done<PathBuf> {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) if name.to_str().is_some() => clean.push(name),
            Component::Normal(_) => {
                return Err("The download holds a name that can't be read.".into());
            }
            Component::CurDir => {}
            _ => {
                return Err("The download holds a file that would land outside its folder.".into());
            }
        }
    }
    Ok(clean)
}

/// Whether a link at `at` could lead out of the folder: it is absolute, goes
/// up further than it lies deep, or goes up again after a name. That name can
/// be another link, and up from where that one leads is anywhere.
fn leads_out(at: &Path, target: &Path) -> bool {
    let mut depth = at.parent().map_or(0, |parent| parent.components().count());
    let mut down = false;
    target.components().any(|part| match part {
        Component::Normal(_) => {
            down = true;
            false
        }
        Component::CurDir => false,
        Component::ParentDir if !down && depth > 0 => {
            depth -= 1;
            false
        }
        _ => true,
    })
}

fn unreadable(error: &dyn std::fmt::Display) -> String {
    format!("The download can't be unpacked: {error}.")
}

fn failed(what: &str, error: &io::Error) -> String {
    format!("Could not {what}: {error}.")
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Windows lets only some users make links.
#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(unix)]
fn runs(about: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    about.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn runs(_: &fs::Metadata) -> bool {
    false
}

/// Makes everything in `root` read-only for its owner and nothing for anybody
/// else, and `program` one that runs. A program can't quietly put a newer one
/// in its place then; it is no wall against one that means to.
#[cfg(unix)]
fn close(root: &Path, program: Option<&Path>) -> io::Result<()> {
    set_modes(root)?;
    program.map_or(Ok(()), |program| set_mode(program, 0o500))
}

#[cfg(not(unix))]
fn close(_: &Path, _: Option<&Path>) -> io::Result<()> {
    Ok(())
}

/// Moves a folder that [`close`] closed: one has to be open for that.
pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    set_mode(from, 0o700)?;
    fs::rename(from, to)?;
    #[cfg(unix)]
    set_mode(to, 0o500)?;
    Ok(())
}

/// Removes a folder that [`close`] closed, or whatever else is there; a link
/// itself, never what it leads to. One that isn't there is removed.
pub(super) fn remove(root: &Path) -> io::Result<()> {
    let about = match root.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        about => about?,
    };
    if !about.is_dir() {
        return fs::remove_file(root);
    }
    #[cfg(unix)]
    open(root)?;
    fs::remove_dir_all(root)
}

/// Folders first, since one can only be read into once it is open.
#[cfg(unix)]
fn open(folder: &Path) -> io::Result<()> {
    set_mode(folder, 0o700)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            open(&entry.path())?;
        }
    }
    Ok(())
}

/// Never follows a link: what it leads to is in the folder and gets its own.
#[cfg(unix)]
fn set_modes(at: &Path) -> io::Result<()> {
    let about = at.symlink_metadata()?;
    if about.is_symlink() {
        return Ok(());
    }
    if about.is_dir() {
        for entry in fs::read_dir(at)? {
            set_modes(&entry?.path())?;
        }
    }
    let mode = if about.is_dir() || runs(&about) {
        0o500
    } else {
        0o400
    };
    set_mode(at, mode)
}

#[cfg(unix)]
fn set_mode(at: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(at, fs::Permissions::from_mode(mode))
}

#[cfg(all(test, unix))]
mod tests;
