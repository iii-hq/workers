// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A host-only overlap index, not a mount opener. The leaf used for I/O must still be the
//! admission FD. At coexistence we also check directory contents: unrelated root inodes
//! alone say nothing about a nested mount or a hard link between the two trees. The host
//! controls the directory topology; a peer with adapter uid/root could change it at will.

use super::*;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;

const DEPTH: usize = 64;
pub(super) const NODE_LIMIT: usize = 8192;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Id {
    dev: u64,
    ino: u64,
    mount: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Witness {
    label: PathBuf,
    chain: Vec<Id>,
}

fn unknown() -> SandboxError {
    refused("cannot prove a controlled, alias-free directory topology")
}

#[cfg(target_os = "linux")]
fn identity(fd: BorrowedFd<'_>) -> Result<Id, SandboxError> {
    let mut st = std::mem::MaybeUninit::<libc::statx>::uninit();
    let mask = libc::STATX_INO | libc::STATX_MNT_ID;
    // SAFETY: borrowed live fd, empty C string and writable statx buffer. Read only on success.
    if unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            mask,
            st.as_mut_ptr(),
        )
    } != 0
    {
        return Err(unknown());
    }
    let st = unsafe { st.assume_init() };
    if st.stx_mask & mask != mask {
        return Err(unknown());
    }
    Ok(Id {
        dev: libc::makedev(st.stx_dev_major, st.stx_dev_minor),
        ino: st.stx_ino,
        mount: st.stx_mnt_id,
    })
}

// Device numbers alone do not distinguish bind views. Keep ordinary build authorization on
// these hosts, but do not turn missing mount-view evidence into a positive reservation.
#[cfg(not(target_os = "linux"))]
fn identity(_: BorrowedFd<'_>) -> Result<Id, SandboxError> {
    Err(refused(
        "sealed write overlap proof requires Linux mount-view identity",
    ))
}

fn index_child(parent: &File, name: &std::ffi::OsStr) -> Result<File, SandboxError> {
    use nix::fcntl::{OFlag, openat};
    #[cfg(target_os = "linux")]
    let walk = OFlag::O_PATH;
    #[cfg(not(target_os = "linux"))]
    let walk = OFlag::O_RDONLY | OFlag::O_NONBLOCK;
    openat(
        parent,
        name,
        walk | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map(File::from)
    .map_err(|_| unknown())
}

fn trusted(file: &File, ancestor: bool) -> Result<(), SandboxError> {
    let m = file.metadata().map_err(state_io)?;
    // Kernel-managed sticky temp directories protect entries owned by this uid/root. A
    // writable grant itself is never a shared sticky directory. No links or special files.
    let uid = unsafe { libc::geteuid() };
    if (m.uid() != uid && m.uid() != 0)
        || (m.mode() & 0o022 != 0 && !(ancestor && m.is_dir() && m.mode() & 0o1000 != 0))
        || (!m.is_dir() && !(m.is_file() && m.nlink() == 1))
    {
        return Err(unknown());
    }
    Ok(())
}

impl Witness {
    pub(super) fn locate(path: &Path) -> Result<(Self, File), SandboxError> {
        if !path.is_absolute() || path.as_os_str().len() >= libc::PATH_MAX as usize {
            return Err(unknown());
        }
        let mut file = File::open("/").map_err(state_io)?;
        let mut label = PathBuf::from("/");
        let mut chain = vec![identity(file.as_fd())?];
        for c in path.components().skip(1) {
            let std::path::Component::Normal(name) = c else {
                return Err(unknown());
            };
            if chain.len() >= DEPTH {
                return Err(unknown());
            }
            trusted(&file, true)?;
            file = index_child(&file, name)?;
            label.push(name);
            chain.push(identity(file.as_fd())?);
        }
        if label.as_os_str() != path.as_os_str() {
            return Err(unknown());
        }
        Ok((Self { label, chain }, file))
    }

    pub(super) fn directory(path: &Path) -> Result<Self, SandboxError> {
        let (w, fd) = Self::locate(path)?;
        trusted(&fd, false)?;
        if !fd.metadata().map_err(state_io)?.is_dir() {
            return Err(unknown());
        }
        Ok(w)
    }

    pub(super) fn pinned(path: &Path, pin: &PinnedMount) -> Result<Self, SandboxError> {
        let (w, index) = Self::locate(path)?;
        trusted(&index, false)?;
        let id = identity(pin.as_fd())?;
        if w.chain.last() != Some(&id) || pin.identity != (id.dev, id.ino) {
            return Err(unknown());
        }
        Ok(w)
    }

    pub(super) fn validate(&self, vms: &WorkerVms, budget: &mut usize) -> Result<(), SandboxError> {
        if vms.admit(&self.label)? != self.label {
            return Err(unknown());
        }
        let (now, fd) = Self::locate(&self.label)?;
        if &now != self {
            return Err(unknown());
        }
        #[cfg(target_os = "linux")]
        {
            // These local filesystems do not allow ordinary directory hard links. Do not
            // assume the same semantics from inode numbers supplied by FUSE or a server.
            let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
            // SAFETY: live fd and writable statfs buffer. Read only on success.
            if unsafe { libc::fstatfs(fd.as_raw_fd(), fs.as_mut_ptr()) } != 0
                || !matches!(
                    unsafe { fs.assume_init() }.f_type,
                    libc::TMPFS_MAGIC
                        | libc::EXT4_SUPER_MAGIC
                        | libc::XFS_SUPER_MAGIC
                        | libc::BTRFS_SUPER_MAGIC
                )
            {
                return Err(refused(
                    "writable overlap index requires a supported local filesystem",
                ));
            }
        }
        audit(
            &fd,
            *self.chain.last().ok_or_else(unknown)?,
            budget,
            self.chain.len(),
        )
    }

    /// For a provisioner-locked direct regular leaf only. EligibleFiles has
    /// excluded manager state (and all configured state roots) by live FD.
    /// Recheck that the indexed leaf and state still occupy distinct devices
    /// and neither chain contains the other; never generalize to directories.
    #[cfg(target_os = "linux")]
    pub(super) fn exclude_eligible_leaf(&self, leaf: &Self) -> Result<(), SandboxError> {
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = leaf.chain.last().ok_or_else(unknown)?;
        let same = |x: &Id, y: &Id| (x.dev, x.ino) == (y.dev, y.ino);
        if a.dev == b.dev
            || self.chain.iter().any(|x| same(x, b))
            || leaf.chain.iter().any(|x| same(x, a))
        {
            return Err(unknown());
        }
        Ok(())
    }

    /// A missing suffix can be made in an ancestor *of* a seal, but never below the seal.
    pub(super) fn exclude(
        &self,
        candidate: &Self,
        missing_suffix: bool,
    ) -> Result<(), SandboxError> {
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = candidate.chain.last().ok_or_else(unknown)?;
        if a.mount != b.mount || a.dev != b.dev {
            return Err(unknown());
        }
        if candidate.chain.contains(a) || (!missing_suffix && self.chain.contains(b)) {
            return Err(refused(
                "writable scopes refer to the same object or overlapping subtrees",
            ));
        }
        Ok(())
    }
}

fn audit(fd: &File, root: Id, budget: &mut usize, depth: usize) -> Result<(), SandboxError> {
    use nix::errno::Errno;
    use nix::fcntl::{OFlag, openat};
    use std::ffi::{CStr, OsStr};
    use std::os::fd::IntoRawFd;
    use std::os::unix::ffi::OsStrExt;
    if *budget == 0 || depth > DEPTH {
        return Err(unknown());
    }
    *budget -= 1;
    trusted(fd, false)?;
    let here = identity(fd.as_fd())?;
    if here.dev != root.dev || here.mount != root.mount {
        return Err(unknown());
    }
    if !fd.metadata().map_err(state_io)?.is_dir() {
        return Ok(());
    }
    // Independent stream for metadata enumeration, relative to the verified directory FD;
    // no regular file is opened for access and no stream changes a mount's file offset.
    let stream_fd = openat(
        fd,
        ".",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map_err(|_| unknown())?;
    struct Stream(std::ptr::NonNull<libc::DIR>);
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0.as_ptr());
            }
        }
    }
    // SAFETY: fdopendir consumes this independent fd on success only.
    let stream = Stream(
        std::ptr::NonNull::new(unsafe { libc::fdopendir(stream_fd.as_raw_fd()) })
            .ok_or_else(unknown)?,
    );
    let _ = stream_fd.into_raw_fd();
    loop {
        Errno::clear();
        // SAFETY: exclusive access to live stream, consume each name before the next read.
        let ent = unsafe { libc::readdir(stream.0.as_ptr()) };
        if ent.is_null() {
            return if Errno::last_raw() == 0 {
                Ok(())
            } else {
                Err(unknown())
            };
        }
        let name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            audit(
                &index_child(fd, OsStr::from_bytes(name))?,
                root,
                budget,
                depth + 1,
            )?;
        }
    }
}
