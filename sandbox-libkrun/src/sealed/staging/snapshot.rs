// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::linux::{Result, check, directory, io_error, limit, rejected};
use crate::cli::local_worker::{BUILD_COPIES, left_out};
use crate::cli::project::WORKER_MANIFEST;
use crate::cli::source_watcher::{ROOT_IGNORED_DIR_NAMES, is_compose_state};
use crate::wire::WorkerSource;
use nix::fcntl::OFlag;
#[cfg(target_os = "linux")]
use nix::fcntl::{OpenHow, ResolveFlag, openat2};

const MAX_BYTES: u64 = 512 << 20;
pub(crate) const MAX_ENTRIES: usize = 64 * 1024;

/// Open the canonical spelling returned by admission, with no symlink at
/// *any* component. Never fall back to a pathname walk on older kernels.
pub(super) fn pin(path: &Path, dir: bool) -> io::Result<File> {
    let rel = path.strip_prefix("/").map_err(io::Error::other)?;
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(io::Error::other("not an absolute object path"));
    }
    #[cfg(target_os = "linux")]
    let flags = if dir {
        OFlag::O_DIRECTORY
    } else {
        OFlag::empty()
    };
    #[cfg(target_os = "linux")]
    return Ok(openat2(
        File::open("/")?,
        rel,
        OpenHow::new()
            .flags(flags | OFlag::O_PATH | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?
    .into());
    // macOS has no `O_PATH`: a folder opened for read; the last part by
    // `entry` (a link is `ELOOP`; any type but a folder or a regular file
    // is refused unopened, so no FIFO blocks and no device is opened).
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsFd;
        let beneath = |rel: &Path| -> io::Result<File> {
            Ok(crate::sealed::platform::open_beneath(
                File::open("/")?.as_fd(),
                rel,
                OFlag::O_RDONLY | OFlag::O_DIRECTORY,
                nix::sys::stat::Mode::empty(),
                false,
            )?
            .into())
        };
        if dir {
            return beneath(rel);
        }
        let (Some(parent), Some(name)) = (rel.parent(), rel.file_name()) else {
            return Err(io::Error::other("not an absolute object path"));
        };
        let parent = if parent.as_os_str().is_empty() {
            File::open("/")?
        } else {
            beneath(parent)?
        };
        let refused = |why: &str| io::Error::other(why.to_owned());
        match entry(&parent, name) {
            Ok(Entry::Dir(f) | Entry::File(f, _)) => Ok(f),
            Ok(Entry::Link(_)) => Err(io::Error::from_raw_os_error(libc::ELOOP)),
            Ok(Entry::Other) => Err(refused("not a folder or a regular file")),
            Err(_) => Err(refused("cannot pin the object")),
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) fn proc_fd(f: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}

/// A readable descriptor of the regular file `f` (a [`pin`]).
pub(super) fn readable(f: &File) -> io::Result<File> {
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    #[cfg(target_os = "linux")]
    return File::open(proc_fd(f));
    // macOS: the pin reads already; the same open file, blocking again.
    #[cfg(target_os = "macos")]
    {
        let file = f.try_clone()?;
        let flags = OFlag::from_bits_truncate(nix::fcntl::fcntl(&file, nix::fcntl::F_GETFL)?);
        nix::fcntl::fcntl(&file, nix::fcntl::F_SETFL(flags - OFlag::O_NONBLOCK))?;
        Ok(file)
    }
}

/// The names in the folder `dir`, without `.` and `..`, read as the walk
/// takes them.
fn names(dir: &File) -> io::Result<Box<dyn Iterator<Item = io::Result<OsString>>>> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(
        fs::read_dir(proc_fd(dir))?.map(|e| e.map(|e| e.file_name())),
    ));
    // macOS: a new open of the same folder, so its read position is its own.
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let stream = nix::dir::Dir::openat(
            dir,
            ".",
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            nix::sys::stat::Mode::empty(),
        )?;
        Ok(Box::new(stream.into_iter().filter_map(
            |entry| match entry {
                Ok(e) => {
                    let name = e.file_name().to_bytes();
                    (name != b"." && name != b"..")
                        .then(|| Ok(std::ffi::OsStr::from_bytes(name).to_owned()))
                }
                Err(e) => Some(Err(e.into())),
            },
        )))
    }
}

/// One entry of a folder in the snapshot walk.
enum Entry {
    Dir(File),
    File(File, Metadata),
    /// A link, by its target text (never followed).
    Link(PathBuf),
    Other,
}

/// The entry `name` of `dir`, never through a link and on `dir`'s file
/// system. Linux: `O_PATH` (a link is opened as itself). macOS: no
/// descriptor of a link there, and a type other than a folder or regular
/// file is never opened.
fn entry(dir: &File, name: &std::ffi::OsStr) -> Result<Entry> {
    #[cfg(target_os = "linux")]
    {
        let fd: File = openat2(
            dir,
            name,
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
                .resolve(
                    ResolveFlag::RESOLVE_BENEATH
                        | ResolveFlag::RESOLVE_NO_SYMLINKS
                        | ResolveFlag::RESOLVE_NO_XDEV,
                ),
        )
        .map_err(|_| rejected())?
        .into();
        let meta = fd.metadata().map_err(io_error)?;
        Ok(if meta.is_dir() {
            Entry::Dir(fd)
        } else if meta.is_file() {
            Entry::File(fd, meta)
        } else if meta.is_symlink() {
            Entry::Link(PathBuf::from(
                nix::fcntl::readlinkat(&fd, "").map_err(|_| rejected())?,
            ))
        } else {
            Entry::Other
        })
    }
    #[cfg(target_os = "macos")]
    {
        use nix::fcntl::AtFlags;
        use nix::sys::stat::{FileStat, Mode, SFlag, fstat, fstatat};
        let kind = |st: &FileStat| SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT;
        let id = |st: &FileStat| (st.st_dev, st.st_ino);
        let first = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| rejected())?;
        // RESOLVE_NO_XDEV: the entry is on its folder's file system.
        if first.st_dev != fstat(dir).map_err(|_| rejected())?.st_dev {
            return Err(rejected());
        }
        let kind = kind(&first);
        if kind == SFlag::S_IFLNK {
            let target = nix::fcntl::readlinkat(dir, name).map_err(|_| rejected())?;
            // Still that link: no swap between the two reads.
            let again = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| rejected())?;
            if id(&again) != id(&first) {
                return Err(rejected());
            }
            return Ok(Entry::Link(PathBuf::from(target)));
        }
        if kind != SFlag::S_IFDIR && kind != SFlag::S_IFREG {
            return Ok(Entry::Other);
        }
        // A swap after the `fstatat` is refused by identity below; the open
        // never blocks and never takes a terminal.
        let fd: File = nix::fcntl::openat(
            dir,
            name,
            OFlag::O_RDONLY
                | OFlag::O_NONBLOCK
                | OFlag::O_NOCTTY
                | OFlag::O_NOFOLLOW
                | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| rejected())?
        .into();
        let meta = fd.metadata().map_err(io_error)?;
        if (meta.dev(), meta.ino()) != (first.st_dev as u64, first.st_ino) {
            return Err(rejected());
        }
        Ok(if meta.is_dir() {
            Entry::Dir(fd)
        } else if meta.is_file() {
            Entry::File(fd, meta)
        } else {
            Entry::Other
        })
    }
}

pub(super) fn private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub(super) fn transfer(
    mut from: impl Read,
    mut to: impl Write,
    size: u64,
    stop: &AtomicBool,
) -> Result<()> {
    let mut buf = [0; 32 * 1024];
    let mut left = size;
    while left != 0 {
        check(stop)?;
        let want = left.min(buf.len() as u64) as usize;
        let n = from.read(&mut buf[..want]).map_err(io_error)?;
        if n == 0 {
            return Err(rejected());
        }
        to.write_all(&buf[..n]).map_err(io_error)?;
        left -= n as u64;
    }
    if from.read(&mut buf[..1]).map_err(io_error)? != 0 {
        return Err(rejected());
    }
    Ok(())
}
fn stamp(m: &Metadata) -> (i64, i64, u64) {
    (m.ctime(), m.ctime_nsec(), m.nlink())
}

// These are host-side administrative inputs, not worker code. Apply at every
// depth and before opening entries (including the tar-style local excludes).
fn private_name(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    is_compose_state(n.as_bytes())
        || n == ".env"
        || n.starts_with(".env.")
        || n.ends_with(".pem")
        || n.ends_with(".key")
        || matches!(
            n.as_str(),
            ".ssh"
                | ".gnupg"
                | ".aws"
                | ".azure"
                | ".kube"
                | ".docker"
                | ".config"
                | ".git"
                | ".netrc"
                | ".npmrc"
                | ".pypirc"
                | ".credentials"
                | "worker-compose.yaml"
                | "worker-compose.yml"
                | "id_rsa"
                | "id_ed25519"
                | ".git-credentials"
        )
}

struct Snapshot<'a> {
    root: crate::sealed::mounts::PinnedSource,
    dest: &'a Path,
    source: &'a WorkerSource,
    built: bool,
    bytes: u64,
    entries: usize,
    links: Vec<PathBuf>,
    stop: &'a AtomicBool,
}

pub(super) fn copy(
    root: crate::sealed::mounts::PinnedSource,
    dest: &Path,
    kind: &WorkerSource,
    built: bool,
    stop: &AtomicBool,
) -> Result<()> {
    directory(dest)?;
    // The enclosing stage remains 0700 on the host. The guest sees only this
    // subtree, exported read-only, and must be able to traverse it as nobody.
    fs::set_permissions(dest, fs::Permissions::from_mode(0o755)).map_err(io_error)?;
    let mut tree = Snapshot {
        root,
        dest,
        source: kind,
        built,
        bytes: 0,
        entries: 0,
        links: Vec::new(),
        stop,
    };
    tree.walk(
        Path::new(""),
        tree.root.dir().try_clone().map_err(io_error)?,
        0,
    )?;
    // Links are copied as links (never dereferenced in the source). Check the
    // resolved chain in the finished, private tree before manifest helpers or
    // the guest can use it. Refuse dangling/external/recursive links.
    let root = File::open(dest).map_err(io_error)?;
    for link in tree.links {
        check(stop)?;
        #[cfg(target_os = "linux")]
        openat2(
            &root,
            &link,
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_CLOEXEC)
                .resolve(
                    ResolveFlag::RESOLVE_BENEATH
                        | ResolveFlag::RESOLVE_NO_MAGICLINKS
                        | ResolveFlag::RESOLVE_NO_XDEV,
                ),
        )
        .map_err(|_| rejected())?;
        #[cfg(target_os = "macos")]
        resolves_beneath(&root, &link).map_err(|_| rejected())?;
    }
    Ok(())
}

/// macOS (no `RESOLVE_BENEATH`): `rel` resolves, links followed, to an
/// object in the tree `root`, never above it, on its file system, in at
/// most 40 links. Only for the finished private tree: nobody else changes
/// it, so each step is the walk the kernel would take.
#[cfg(target_os = "macos")]
fn resolves_beneath(root: &File, rel: &Path) -> io::Result<()> {
    use nix::fcntl::AtFlags;
    use nix::sys::stat::{SFlag, fstat, fstatat};
    use std::collections::VecDeque;
    let escape = || io::Error::from_raw_os_error(libc::EXDEV);
    let dev = fstat(root)?.st_dev;
    let mut todo: VecDeque<OsString> = VecDeque::new();
    let push = |todo: &mut VecDeque<OsString>, path: &Path| -> io::Result<()> {
        if path.is_absolute() {
            return Err(escape());
        }
        for c in path.components().rev() {
            match c {
                Component::Normal(n) => todo.push_front(n.to_owned()),
                Component::ParentDir => todo.push_front("..".into()),
                Component::CurDir => (),
                _ => return Err(escape()),
            }
        }
        Ok(())
    };
    push(&mut todo, rel)?;
    let mut at: Vec<OsString> = Vec::new();
    let mut links = 0;
    while let Some(name) = todo.pop_front() {
        if name == ".." {
            at.pop().ok_or_else(escape)?;
            continue;
        }
        at.push(name);
        let here: PathBuf = at.iter().collect();
        let st = fstatat(root, &here, AtFlags::AT_SYMLINK_NOFOLLOW)?;
        if st.st_dev != dev {
            return Err(escape());
        }
        if SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT == SFlag::S_IFLNK {
            links += 1;
            if links > 40 {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            let target = PathBuf::from(nix::fcntl::readlinkat(root, &here)?);
            at.pop();
            push(&mut todo, &target)?;
        }
    }
    Ok(())
}

impl Snapshot<'_> {
    fn walk(&mut self, rel: &Path, dir: File, depth: usize) -> Result<()> {
        if depth > 48 {
            return Err(limit());
        }
        self.root.check_directory(&dir).map_err(|_| rejected())?;
        let before = dir.metadata().map_err(io_error)?;
        for name in names(&dir).map_err(io_error)? {
            check(self.stop)?;
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err(limit());
            }
            let name = name.map_err(io_error)?;
            let name = name.to_str().ok_or_else(rejected)?;
            let local = matches!(self.source, WorkerSource::Local { .. });
            if private_name(name)
                || (depth == 0 && name == "init.krun")
                || (local
                    && left_out(if self.built { &[] } else { BUILD_COPIES }).any(|n| n == name))
            {
                continue;
            }
            let path = rel.join(name);
            // A built package's host files are only re-validation input: its
            // code is already in the image. Do not stage its dependency tree.
            if self.built
                && !local
                && path != Path::new(WORKER_MANIFEST)
                && !matches!(self.source, WorkerSource::Binary { executable, .. } if Path::new(executable).starts_with(&path))
            {
                continue;
            }
            let out = self.dest.join(&path);
            match entry(&dir, name.as_ref())? {
                Entry::Dir(fd) => {
                    if local && depth == 0 && ROOT_IGNORED_DIR_NAMES.contains(&name) {
                        continue;
                    }
                    directory(&out)?;
                    fs::set_permissions(&out, fs::Permissions::from_mode(0o755))
                        .map_err(io_error)?;
                    self.walk(&path, fd, depth + 1)?;
                }
                Entry::File(fd, meta) if meta.nlink() == 1 => {
                    if path == Path::new(WORKER_MANIFEST)
                        && meta.len() > crate::cli::project::MAX_LOCAL_MANIFEST_BYTES
                    {
                        return Err(rejected());
                    }
                    self.bytes += meta.len().min(MAX_BYTES + 1);
                    if self.bytes > MAX_BYTES {
                        return Err(limit());
                    }
                    let input = readable(&fd).map_err(io_error)?;
                    let output = private_file(&out).map_err(io_error)?;
                    transfer(input, &output, meta.len(), self.stop)?;
                    if stamp(&meta) != stamp(&fd.metadata().map_err(io_error)?) {
                        return Err(rejected());
                    }
                    output
                        .set_permissions(fs::Permissions::from_mode(if meta.mode() & 0o111 == 0 {
                            0o644
                        } else {
                            0o755
                        }))
                        .map_err(io_error)?;
                }
                Entry::Link(target) if path != Path::new(WORKER_MANIFEST) => {
                    if target.is_absolute() || self.built && !local {
                        return Err(rejected());
                    }
                    std::os::unix::fs::symlink(target, out).map_err(io_error)?;
                    self.links.push(path);
                }
                _ => return Err(rejected()),
            }
        }
        self.root.check_directory(&dir).map_err(|_| rejected())?;
        if stamp(&before) != stamp(&dir.metadata().map_err(io_error)?) {
            return Err(rejected());
        }
        Ok(())
    }
}
