// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A deliberately narrow host profile. Both movable names are mount roots, with
//! no intervening renameable ancestor. Polling mountinfo is NOT a rename barrier.
use super::{PinId, denied};
use nix::{
    fcntl::{OFlag, open, openat},
    sys::stat::Mode,
};
use std::{
    fs::{self, File},
    io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
};
use uuid::Uuid;

pub(super) const PROJECT: &str = "/iii-note-project";
const DIR: OFlag = OFlag::O_DIRECTORY
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);
pub(super) fn directory(path: &str) -> io::Result<File> {
    Ok(open(path, DIR | OFlag::O_RDONLY, Mode::empty())?.into())
}
fn child(dir: &File, name: &str) -> io::Result<File> {
    Ok(openat(dir, name, DIR | OFlag::O_PATH, Mode::empty())?.into())
}
pub(super) fn directory_id(file: &File) -> io::Result<PinId> {
    if !file.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    PinId::from_pin(file)
}
pub(super) fn exclusive(file: &File) -> io::Result<()> {
    // SAFETY: flock borrows the fd; the open file description retains the lock.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn mnt_id(file: &File) -> io::Result<u64> {
    fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?
        .lines()
        .find_map(|s| s.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(|| denied("kernel mount ID unavailable"))
}

struct Mount<'a> {
    id: u64,
    parent: u64,
    dev: &'a str,
    root: &'a str,
    path: &'a str,
    opts: &'a str,
    private: bool,
    kind: &'a str,
    super_opts: &'a str,
}
fn topology(text: &str) -> io::Result<Vec<Mount<'_>>> {
    text.lines()
        .map(|line| {
            let invalid = || denied("unrecognized kernel mount topology");
            let (a, b) = line.split_once(" - ").ok_or_else(invalid)?;
            let mut a = a.split(' ');
            let mut b = b.split(' ');
            Ok(Mount {
                id: a.next().and_then(|s| s.parse().ok()).ok_or_else(invalid)?,
                parent: a.next().and_then(|s| s.parse().ok()).ok_or_else(invalid)?,
                dev: a.next().ok_or_else(invalid)?,
                root: a.next().ok_or_else(invalid)?,
                path: a.next().ok_or_else(invalid)?,
                opts: a.next().ok_or_else(invalid)?,
                private: a.next().is_none(),
                kind: b.next().ok_or_else(invalid)?,
                super_opts: b.nth(1).ok_or_else(invalid)?,
            })
        })
        .collect()
}
fn at<'a>(mounts: &'a [Mount<'a>], path: &str) -> io::Result<&'a Mount<'a>> {
    let mut matches = mounts.iter().filter(|m| m.path == path);
    let m = matches
        .next()
        .ok_or_else(|| denied("managed mount missing"))?;
    if matches.next().is_some() || !m.private {
        return Err(denied("stacked or propagating managed mount"));
    }
    Ok(m)
}
fn isolated(m: &Mount<'_>, mounts: &[Mount<'_>]) -> bool {
    m.root == "/"
        && mounts.iter().filter(|m2| m.dev == m2.dev).count() == 1
        && ["rw", "nodev", "noexec", "nosuid"]
            .into_iter()
            .all(|opt| m.opts.split(',').any(|s| s == opt))
}

pub(super) struct Project {
    pub(super) dir: File,
    pub(super) id: PinId,
    root: u64,
    mount: u64,
    uid: u32,
}
impl Project {
    pub(super) fn verify(input: &File) -> io::Result<Self> {
        let id = directory_id(input)?;
        let dir = directory(PROJECT)?;
        let root = directory("/")?;
        let root_meta = root.metadata()?;
        let meta = dir.metadata()?;
        // SAFETY: process credential getters have no pointer arguments.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        if uid == 0
            || gid == 0
            || unsafe { libc::getuid() != uid || libc::getgid() != gid }
            || meta.uid() != uid
            || meta.gid() != gid
            || meta.mode() & 0o7777 != 0o711
            || root_meta.uid() != 0
            || root_meta.mode() & 0o022 != 0
            || directory_id(&dir)? != id
        {
            return Err(denied("not the delegated service project"));
        }
        let status = fs::read_to_string("/proc/self/status")?;
        for key in ["CapPrm:", "CapEff:", "CapAmb:", "CapInh:"] {
            if !status.lines().any(|s| {
                s.strip_prefix(key)
                    .is_some_and(|v| u64::from_str_radix(v.trim(), 16) == Ok(0))
            }) {
                return Err(denied("privileged publisher identity"));
            }
        }
        exclusive(&dir)?;
        let project = Self {
            root: mnt_id(&root)?,
            mount: mnt_id(&dir)?,
            dir,
            id,
            uid,
        };
        project.check(None)?;
        Ok(project)
    }
    fn check(&self, target: Option<(&str, u64)>) -> io::Result<()> {
        let meta = self.dir.metadata()?;
        if meta.uid() != self.uid
            || meta.gid() != unsafe { libc::getegid() }
            || meta.mode() & 0o7777 != 0o711
        {
            return Err(denied("delegated project permissions changed"));
        }
        self.check_table(&fs::read_to_string("/proc/self/mountinfo")?, target)
    }
    fn check_table(&self, text: &str, target: Option<(&str, u64)>) -> io::Result<()> {
        let mounts = topology(text)?;
        let root = at(&mounts, "/")?;
        let p = at(&mounts, PROJECT)?;
        if root.id != self.root
            || root.root != "/"
            || p.parent != root.id
            || p.id != self.mount
            || p.kind != "tmpfs"
            || !isolated(p, &mounts)
        {
            return Err(denied("project is not an isolated direct mount root"));
        }
        if mounts.iter().any(|m| {
            m.path
                .strip_prefix(PROJECT)
                .is_some_and(|s| s.starts_with('/'))
                && !target.is_some_and(|(path, _)| m.path == path)
        }) {
            return Err(denied("unexpected project submount"));
        }
        if let Some((path, id)) = target {
            let f = at(&mounts, path)?;
            let owner = format!("user_id={}", self.uid);
            if f.id != id
                || f.parent != p.id
                || f.kind != "fuse"
                || !isolated(f, &mounts)
                || ![owner.as_str(), "allow_other", "default_permissions"]
                    .into_iter()
                    .all(|opt| f.super_opts.split(',').any(|s| s == opt))
            {
                return Err(denied("publisher is not the isolated owned child mount"));
            }
        }
        Ok(())
    }
    pub(super) fn create_target(&self) -> io::Result<(String, File)> {
        let name = format!("notes-{}", Uuid::new_v4().simple());
        nix::sys::stat::mkdirat(&self.dir, name.as_str(), Mode::S_IRWXU)?;
        let pin = child(&self.dir, &name)?;
        Ok((name, pin))
    }
    pub(super) fn discard(&self, name: &str, original: &File) -> io::Result<()> {
        self.check(None)?;
        let now = child(&self.dir, name)?;
        if mnt_id(&now)? != self.mount || directory_id(&now)? != directory_id(original)? {
            return Err(denied("not the original uncovered target"));
        }
        nix::unistd::unlinkat(&self.dir, name, nix::unistd::UnlinkatFlags::RemoveDir)?;
        Ok(())
    }
    pub(super) fn capture(self, name: String, underlay: File) -> io::Result<Placement> {
        let path = format!("{PROJECT}/{name}");
        let folder = child(&self.dir, &name)?;
        let mount = mnt_id(&folder)?;
        self.check(Some((&path, mount)))?;
        Ok(Placement {
            project: self,
            folder,
            mount,
            name,
            path,
            underlay,
        })
    }
}

pub(super) struct Placement {
    pub(super) project: Project,
    folder: File,
    pub(super) underlay: File,
    mount: u64,
    pub(super) name: String,
    pub(super) path: String,
}
impl Placement {
    /// fdinfo on O_PATH pins works even when the disconnected FUSE root no longer
    /// answers getattr. Do not issue an unmount against a replacement name.
    pub(super) fn check(&self) -> io::Result<()> {
        self.project.check(Some((&self.path, self.mount)))?;
        if mnt_id(&directory(PROJECT)?)? != self.project.mount
            || mnt_id(&child(&self.project.dir, &self.name)?)? != self.mount
        {
            return Err(denied("publisher placement lost"));
        }
        Ok(())
    }
    pub(super) fn folder_id(&self) -> io::Result<PinId> {
        directory_id(&self.folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn topology_requires_the_exact_private_direct_child_not_a_label() {
        let d = tempfile::tempdir().unwrap();
        let dir = File::open(d.path()).unwrap();
        let project = Project {
            id: directory_id(&dir).unwrap(),
            dir,
            root: 1,
            mount: 2,
            uid: 505,
        };
        let path = "/iii-note-project/notes-a";
        let table = "1 0 8:1 / / rw - ext4 /dev/root rw\n2 1 0:20 / /iii-note-project rw,nodev,nosuid,noexec - tmpfs tmpfs rw\n3 2 0:30 / /iii-note-project/notes-a rw,nodev,nosuid,noexec - fuse unrelated-label rw,user_id=505,default_permissions,allow_other\n";
        let check = |s: &str| project.check_table(s, Some((path, 3)));
        assert!(check(table).is_ok()); // Parser check only; cannot mint a grant.
        for bad in [
            table.replace("3 2", "3 1"),
            table.replace("3 2", "4 2"),
            table.replace(
                " / /iii-note-project/notes-a",
                " /sub /iii-note-project/notes-a",
            ),
            table.replace("- fuse", "shared:3 - fuse"),
            table.replace("505", "506"),
            table.replace("allow_other", "ro"),
            table.replace("default_permissions", "rw"),
            format!("{table}4 1 0:30 / /alias rw - fuse other rw\n"),
            format!("{table}4 3 0:40 / {path}/sub rw - tmpfs tmpfs rw\n"),
        ] {
            assert!(check(&bad).is_err());
        }
    }
}
