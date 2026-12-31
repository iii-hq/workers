//! Tells whether an installed program is still the one that was installed.

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a folder held when a program was installed into it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Seal {
    /// Of every file's name, kind and content.
    whole: String,
    /// Of every file's name, kind, size, place on the disk and time of its
    /// last change, which is read in no time. It differs after a file was
    /// touched, and also after a folder was moved to another disk.
    quick: String,
}

impl Seal {
    /// Reads every file in `root`.
    pub(crate) fn of(root: &Path) -> io::Result<Self> {
        Ok(Self {
            whole: sum(root, true)?,
            quick: sum(root, false)?,
        })
    }

    /// Whether `root` holds what it did. Reads the files themselves only when
    /// something about them differs.
    pub(crate) fn holds(&self, root: &Path) -> io::Result<bool> {
        // Without a time of change that nobody can set, only the content tells.
        let untouched = cfg!(unix) && sum(root, false)? == self.quick;
        Ok(untouched || sum(root, true)? == self.whole)
    }

    /// `holds` for telling a person, before no start: with the `last` look at
    /// `root` the files are read again only when one was touched since.
    pub(crate) fn look(&self, root: &Path, last: Option<Look>) -> io::Result<Look> {
        let quick = sum(root, false)?;
        // As in `holds`: elsewhere the same `quick` can be other content.
        if let Some(last) = last.filter(|last| cfg!(unix) && last.quick == quick) {
            return Ok(last);
        }
        let holds = self.holds(root)?;
        Ok(Look { quick, holds })
    }
}

/// What a look at a folder found.
#[derive(Debug, Clone)]
pub(crate) struct Look {
    quick: String,
    pub(crate) holds: bool,
}

/// One checksum over all of `root`: over what the files hold with `content`,
/// else over what the disk says about them.
fn sum(root: &Path, content: bool) -> io::Result<String> {
    let mut all = Sha256::new();
    add(root, "", content, &mut all)?;
    Ok(format!("{:x}", all.finalize()))
}

/// Adds what is at `at`, known as `name` from the folder on. Each part goes
/// in with its length before it, so that no two folders give the same.
fn add(at: &Path, name: &str, content: bool, all: &mut Sha256) -> io::Result<()> {
    let about = at.symlink_metadata()?;
    let mut part = |bytes: &[u8]| {
        all.update((bytes.len() as u64).to_le_bytes());
        all.update(bytes);
    };
    part(name.as_bytes());
    if about.is_symlink() {
        part(b"link");
        part(fs::read_link(at)?.as_os_str().as_encoded_bytes());
        return Ok(());
    }
    if about.is_dir() {
        part(b"folder");
        let mut names = Vec::new();
        for entry in fs::read_dir(at)? {
            let name = entry?.file_name().into_string();
            // One a program can't have brought: iii unpacks only names it can read.
            names.push(name.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?);
        }
        names.sort_unstable();
        part(&(names.len() as u64).to_le_bytes());
        for inner in names {
            add(&at.join(&inner), &format!("{name}/{inner}"), content, all)?;
        }
        return Ok(());
    }
    if !about.is_file() {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    part(if runs(&about) { b"program" } else { b"file" });
    part(&match content {
        true => read(at)?,
        false => stamp(&about),
    });
    Ok(())
}

fn read(at: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(at)?;
    let (mut sum, mut buffer) = (Sha256::new(), vec![0; 256 * 1024]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(sum.finalize().to_vec()),
            read => sum.update(&buffer[..read]),
        }
    }
}

/// The time of change is the disk's own: a program can set the time a file was
/// last written, but not this one.
#[cfg(unix)]
fn stamp(about: &Metadata) -> Vec<u8> {
    use std::os::unix::fs::MetadataExt;
    let numbers = [
        about.len() as i64,
        about.dev() as i64,
        about.ino() as i64,
        about.ctime(),
        about.ctime_nsec(),
    ];
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

#[cfg(not(unix))]
fn stamp(about: &Metadata) -> Vec<u8> {
    about.len().to_le_bytes().to_vec()
}

#[cfg(unix)]
fn runs(about: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    about.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn runs(_: &Metadata) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    /// A program with a file, a folder and a link.
    fn installed() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("files");
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("agent"), "one").unwrap();
        fs::write(root.join("lib/data"), "two").unwrap();
        symlink("lib/data", root.join("current")).unwrap();
        (dir, root)
    }

    #[test]
    fn an_untouched_folder_holds_and_so_does_a_copy_of_it() {
        let (dir, root) = installed();
        let seal = Seal::of(&root).unwrap();
        assert!(seal.holds(&root).unwrap());
        // Restored from a backup: other places on the disk, the same content.
        let moved = dir.path().join("moved");
        fs::create_dir_all(moved.join("lib")).unwrap();
        fs::copy(root.join("agent"), moved.join("agent")).unwrap();
        fs::copy(root.join("lib/data"), moved.join("lib/data")).unwrap();
        symlink("lib/data", moved.join("current")).unwrap();
        assert_ne!(sum(&moved, false).unwrap(), seal.quick);
        assert!(seal.holds(&moved).unwrap());
    }

    #[test]
    fn any_change_is_noticed() {
        type Change = fn(&Path);
        let changes: [(&str, Change); 7] = [
            ("content", |root| {
                fs::write(root.join("agent"), "ONE").unwrap()
            }),
            ("a content of the same size and time", |root| {
                let at = root.join("lib/data");
                let written = at.metadata().unwrap().modified().unwrap();
                fs::write(&at, "TWO").unwrap();
                let file = File::options().write(true).open(&at).unwrap();
                file.set_modified(written).unwrap();
            }),
            ("a new file", |root| {
                fs::write(root.join("lib/new"), "").unwrap()
            }),
            ("a file gone", |root| {
                fs::remove_file(root.join("lib/data")).unwrap()
            }),
            ("another name", |root| {
                fs::rename(root.join("agent"), root.join("agents")).unwrap()
            }),
            ("a link elsewhere", |root| {
                fs::remove_file(root.join("current")).unwrap();
                symlink("agent", root.join("current")).unwrap();
            }),
            ("a file that runs now", |root| {
                let runs = fs::Permissions::from_mode(0o700);
                fs::set_permissions(root.join("lib/data"), runs).unwrap();
            }),
        ];
        for (what, change) in changes {
            let (_dir, root) = installed();
            let seal = Seal::of(&root).unwrap();
            // Older Linux kernels count the time of a change in steps.
            std::thread::sleep(std::time::Duration::from_millis(20));
            change(&root);
            assert!(!seal.holds(&root).unwrap(), "{what}");
        }
    }

    #[test]
    fn a_folder_that_is_gone_holds_nothing() {
        let (_dir, root) = installed();
        let seal = Seal::of(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(seal.holds(&root).is_err());
    }
}
