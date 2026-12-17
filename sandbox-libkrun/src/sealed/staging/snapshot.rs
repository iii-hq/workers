// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::linux::{Result, check, directory, io_error, limit, rejected};
use crate::cli::local_worker::{BUILD_COPIES, left_out};
use crate::cli::project::WORKER_MANIFEST;
use crate::cli::source_watcher::{ROOT_IGNORED_DIR_NAMES, is_compose_state};
use crate::wire::WorkerSource;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};

const MAX_BYTES: u64 = 512 << 20;
const MAX_ENTRIES: usize = 64 * 1024;

/// Open the canonical spelling returned by admission, with no symlink at
/// *any* component. Never fall back to a pathname walk on older kernels.
pub(super) fn pin(path: &Path, dir: bool) -> io::Result<File> {
    let rel = path.strip_prefix("/").map_err(io::Error::other)?;
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(io::Error::other("not an absolute object path"));
    }
    let flags = if dir {
        OFlag::O_DIRECTORY
    } else {
        OFlag::empty()
    };
    Ok(openat2(
        File::open("/")?,
        rel,
        OpenHow::new()
            .flags(flags | OFlag::O_PATH | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?
    .into())
}

pub(super) fn proc_fd(f: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}
pub(super) fn readable(f: &File) -> io::Result<File> {
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    File::open(proc_fd(f))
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
        for entry in fs::read_dir(proc_fd(&dir)).map_err(io_error)? {
            check(self.stop)?;
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err(limit());
            }
            let name = entry.map_err(io_error)?.file_name();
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
            let fd: File = openat2(
                &dir,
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
            let out = self.dest.join(&path);
            if meta.is_dir() {
                if local && depth == 0 && ROOT_IGNORED_DIR_NAMES.contains(&name) {
                    continue;
                }
                directory(&out)?;
                fs::set_permissions(&out, fs::Permissions::from_mode(0o755)).map_err(io_error)?;
                self.walk(&path, fd, depth + 1)?;
            } else if meta.is_file() && meta.nlink() == 1 {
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
            } else if meta.is_symlink() && path != Path::new(WORKER_MANIFEST) {
                let target = nix::fcntl::readlinkat(&fd, "").map_err(|_| rejected())?;
                let target = Path::new(&target);
                if target.is_absolute() || self.built && !local {
                    return Err(rejected());
                }
                std::os::unix::fs::symlink(target, out).map_err(io_error)?;
                self.links.push(path);
            } else {
                return Err(rejected());
            }
        }
        self.root.check_directory(&dir).map_err(|_| rejected())?;
        if stamp(&before) != stamp(&dir.metadata().map_err(io_error)?) {
            return Err(rejected());
        }
        Ok(())
    }
}
