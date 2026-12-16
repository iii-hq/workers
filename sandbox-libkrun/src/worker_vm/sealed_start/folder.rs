// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Manager-only authority: the folder proxy's loss signal, the exact
//! project's placement and the private manager sessions. No pin enters the
//! boot descriptor manifest.

use super::*;
use crate::sealed::mounts::ObjectIdentity;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd};
use std::path::Component;
use tokio::io::unix::AsyncFd;

fn ordinary(c: Component<'_>) -> bool {
    matches!(c, Component::Normal(n) if !is_compose_state(n.as_encoded_bytes()))
}

/// The exact project `path`, opened `O_PATH` from `/` without symlinks.
fn open_project(path: &Path) -> io::Result<File> {
    let relative = path
        .strip_prefix("/")
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    if relative.as_os_str().is_empty() || !relative.components().all(ordinary) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let how = OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    Ok(openat2(File::open("/")?, relative, how)?.into())
}

/// A directory's device, inode and unique mount ID: the same directory
/// reached through another mount is not the same placement.
fn project_id(file: &File) -> io::Result<(ObjectIdentity, u64)> {
    if !file.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mask = libc::STATX_INO | libc::STATX_MNT_ID_UNIQUE;
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: the fd and the output live through statx; AT_EMPTY_PATH queries the fd itself.
    if unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            mask,
            out.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statx succeeded; every field is checked before use.
    let stat = unsafe { out.assume_init() };
    if stat.stx_mask & mask != mask || stat.stx_mnt_id == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok((
        (
            libc::makedev(stat.stx_dev_major, stat.stx_dev_minor),
            stat.stx_ino,
        ),
        stat.stx_mnt_id,
    ))
}

/// Non-consuming liveness evidence, not ownership or authority: an epoll set
/// that becomes readable on input or a hang-up of what it watches (the
/// proxy's control end and its pidfd), never on TreeFs traffic.
pub(super) struct Health(AsyncFd<File>);
impl Health {
    /// Watches each `(fd, epoll events)`; HUP and ERR are always reported.
    /// Call in a Tokio runtime. A closed fd leaves the set.
    #[allow(dead_code)] // The folder proxy uses it (next commit).
    pub(super) fn watching(fds: &[(BorrowedFd<'_>, i32)]) -> io::Result<Self> {
        // SAFETY: no pointer arguments; a fresh fd on success.
        let raw = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a fresh descriptor owned only here.
        let set = unsafe { File::from_raw_fd(raw) };
        for (fd, events) in fds {
            let mut event = libc::epoll_event {
                events: *events as u32,
                u64: 0,
            };
            // SAFETY: both fds and the event are live for the call.
            if unsafe { libc::epoll_ctl(raw, libc::EPOLL_CTL_ADD, fd.as_raw_fd(), &mut event) } < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        // SAFETY: the owned epoll descriptor stays open as long as the AsyncFd.
        unsafe { AsyncFd::register(set) }
            .map(Self)
            .map_err(|e| io::Error::other(e.to_string()))
    }
    pub(super) fn live(&self) -> bool {
        let mut event = libc::pollfd {
            fd: self.0.get_ref().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized descriptor; zero timeout cannot block.
        unsafe { libc::poll(&mut event, 1, 0) == 0 }
    }
    pub(super) async fn lost(&self) {
        let _ = self.0.readable().await;
    }
}

impl WorkerVms {
    /// The exact project `root`, held as `project`: their identities must match.
    fn place_exact(mut self, project: File, root: &Path) -> io::Result<Self> {
        let expected = open_project(root)?;
        if project_id(&expected)? != project_id(&project)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.project_placement = Some(project);
        Ok(self)
    }

    /// The exact project is the one host root.
    pub(crate) fn with_exact_project(self, project: File) -> io::Result<Self> {
        let [root] = self.roots.as_slice() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let root = root.clone();
        self.place_exact(project, &root)
    }

    /// F10b: the exact project `root`, held as `project`, apart from the
    /// source root (a mixed run). Requires the identity of `project` to
    /// equal that of `root`.
    pub(crate) fn with_exact_placement(self, project: File, root: PathBuf) -> io::Result<Self> {
        let mut vms = self.place_exact(project, &root)?;
        vms.exact_root = Some(root);
        Ok(vms)
    }

    pub(crate) fn has_exact_project(&self) -> bool {
        self.project_placement.is_some()
    }

    /// F12 v2: one run with host folders (any mode, plain host paths) and
    /// exact files. Both boundaries serve every folder and mediate every
    /// exact file, so the run takes the selected boundary.
    pub(crate) async fn private_grants_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        self.private_folder_exchange(req, parent, output, select, boot_command)
            .await
    }

    pub(crate) async fn private_exact_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        let mediated = super::jail_mediates(&req.seal.mounts);
        self.private_folder_exchange(
            req,
            parent,
            output,
            move || match select()? {
                SealBoundary::Vm => Ok(SealBoundary::Vm),
                SealBoundary::Jail if mediated => Ok(SealBoundary::Jail),
                _ => Err(SandboxError::BoundaryUnavailable(
                    super::EXACT_FILES_NEED_VM.into(),
                )),
            },
            boot_command,
        )
        .await
    }
}

#[cfg(test)]
mod tests;
