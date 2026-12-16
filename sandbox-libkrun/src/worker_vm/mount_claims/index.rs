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
    /// A host-admitted exact file (rev 3.4): it is compared by the host rule
    /// and audited against the host file system list, also when a later
    /// generation or build reads it from the ledger.
    #[serde(default, skip_serializing_if = "is_false")]
    host: bool,
}

fn is_false(flag: &bool) -> bool {
    !flag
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
        Ok((
            Self {
                label,
                chain,
                host: false,
            },
            file,
        ))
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

    /// Rev 3.4: a host-admitted exact file, compared and audited by the host
    /// rules.
    #[cfg(target_os = "linux")]
    pub(super) fn host_leaf(path: &Path, pin: &PinnedMount) -> Result<Self, SandboxError> {
        let mut w = Self::pinned(path, pin)?;
        w.host = true;
        Ok(w)
    }

    pub(super) fn validate(&self, vms: &WorkerVms, budget: &mut usize) -> Result<(), SandboxError> {
        if vms.admit(&self.label)? != self.label {
            return Err(unknown());
        }
        let (mut now, fd) = Self::locate(&self.label)?;
        now.host = self.host;
        if &now != self {
            return Err(unknown());
        }
        #[cfg(target_os = "linux")]
        if self.host {
            let kind = nix::sys::statfs::fstatfs(&fd)
                .map_err(|_| unknown())?
                .filesystem_type();
            if let Some(refusal) = host_filesystem_refusal(kind) {
                return Err(refusal);
            }
        }
        #[cfg(target_os = "linux")]
        if !self.host {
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

    /// Rev 3.4: the control (the adapter base) against a host-admitted leaf.
    #[cfg(target_os = "linux")]
    pub(super) fn exclude_host_leaf(&self, leaf: &Self) -> Result<(), SandboxError> {
        self.host_rule(leaf, false)
    }

    /// Rev 3.4: the rule when either scope is a host-admitted leaf.
    /// - Another device: disjoint, unless one chain holds the other (a mount
    ///   of that file system inside it), which is refused. Identities match
    ///   by (device, inode), so a bind view of the same directory matches.
    /// - The same device and mount: the `exclude` rule.
    /// - The same device on another mount (a bind alias): unknown.
    fn host_rule(&self, other: &Self, missing_suffix: bool) -> Result<(), SandboxError> {
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = other.chain.last().ok_or_else(unknown)?;
        let overlap =
            || refused("writable scopes refer to the same object or overlapping subtrees");
        if a.dev != b.dev {
            let same = |x: &Id, y: &Id| (x.dev, x.ino) == (y.dev, y.ino);
            if other.chain.iter().any(|x| same(x, a))
                || (!missing_suffix && self.chain.iter().any(|x| same(x, b)))
            {
                return Err(overlap());
            }
            return Ok(());
        }
        if a.mount != b.mount {
            return Err(unknown());
        }
        if other.chain.contains(a) || (!missing_suffix && self.chain.contains(b)) {
            return Err(overlap());
        }
        Ok(())
    }

    /// A missing suffix can be made in an ancestor *of* a seal, but never below the seal.
    pub(super) fn exclude(
        &self,
        candidate: &Self,
        missing_suffix: bool,
    ) -> Result<(), SandboxError> {
        if self.host || candidate.host {
            return self.host_rule(candidate, missing_suffix);
        }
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

/// Rev 3.4: a host-admitted leaf may be on any local file system except
/// those whose names or identities are not stable, and overlayfs.
#[cfg(target_os = "linux")]
fn host_filesystem_refusal(kind: nix::sys::statfs::FsType) -> Option<SandboxError> {
    let name = crate::sealed::mounts::unstable_filesystem(kind)
        .or((kind == nix::sys::statfs::OVERLAYFS_SUPER_MAGIC).then_some("overlayfs"))?;
    Some(SandboxError::BoundaryUnavailable(format!(
        "a writable exact file: filesystem {name} is not supported \
         (names and identities are not stable)"
    )))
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

#[cfg(all(test, target_os = "linux"))]
mod host_tests {
    use super::*;

    fn at(dev: u64, ino: u64, mount: u64) -> Id {
        Id { dev, ino, mount }
    }
    fn witness(chain: Vec<Id>, host: bool) -> Witness {
        Witness {
            label: PathBuf::from("/synthetic"),
            chain,
            host,
        }
    }
    /// The adapter state: `/` (dev 1) > home > base, all on mount 1.
    fn state() -> Witness {
        witness(vec![at(1, 2, 1), at(1, 10, 1), at(1, 20, 1)], false)
    }
    fn leaf(chain: Vec<Id>) -> Witness {
        witness(chain, true)
    }
    fn overlap(e: SandboxError) -> bool {
        e.to_string().contains("overlapping subtrees")
    }
    fn unknown_topology(e: SandboxError) -> bool {
        e.to_string().contains("alias-free directory topology")
    }

    #[test]
    fn another_device_is_disjoint_unless_one_chain_holds_the_other() {
        // `/data` is its own file system (dev 2): disjoint.
        let data = leaf(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)]);
        state().exclude_host_leaf(&data).unwrap();
        // A file system mounted inside the state (dev 3 at base/mnt).
        let inside = leaf(vec![
            at(1, 2, 1),
            at(1, 10, 1),
            at(1, 20, 1),
            at(3, 2, 3),
            at(3, 7, 3),
        ]);
        assert!(overlap(state().exclude_host_leaf(&inside).unwrap_err()));
        // A bind view of the state on another mount still matches by
        // (device, inode).
        let view = leaf(vec![at(4, 2, 4), at(1, 20, 5), at(4, 9, 4)]);
        assert!(overlap(state().exclude_host_leaf(&view).unwrap_err()));
    }

    #[test]
    fn the_same_device_and_mount_keeps_the_exclude_rule() {
        let project = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 30, 1), at(1, 31, 1)]);
        state().exclude_host_leaf(&project).unwrap();
        let in_state = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 20, 1), at(1, 21, 1)]);
        assert!(overlap(state().exclude_host_leaf(&in_state).unwrap_err()));
        // Two writable scopes of one run: the same file, or two files.
        assert!(overlap(project.exclude(&project, false).unwrap_err()));
        let other = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 30, 1), at(1, 32, 1)]);
        project.exclude(&other, false).unwrap();
    }

    #[test]
    fn the_same_device_on_another_mount_is_unknown() {
        let alias = leaf(vec![at(1, 2, 1), at(1, 40, 5), at(1, 41, 5)]);
        assert!(unknown_topology(
            state().exclude_host_leaf(&alias).unwrap_err()
        ));
        // Also between scopes, in either order.
        let project = leaf(vec![at(1, 2, 1), at(1, 30, 1), at(1, 31, 1)]);
        assert!(unknown_topology(
            project.exclude(&alias, false).unwrap_err()
        ));
        assert!(unknown_topology(
            alias.exclude(&project, false).unwrap_err()
        ));
    }

    #[test]
    fn a_host_leaf_takes_the_host_rule_against_any_scope() {
        // A held host leaf on dev 2 against a build output on dev 1 (a
        // missing suffix): disjoint.
        let held = leaf(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)]);
        let build = witness(vec![at(1, 2, 1), at(1, 10, 1), at(1, 50, 1)], false);
        held.exclude(&build, true).unwrap();
        // A build output above the held leaf: only a missing suffix passes.
        let above = witness(vec![at(1, 2, 1), at(2, 2, 2)], false);
        held.exclude(&above, true).unwrap();
        assert!(overlap(held.exclude(&above, false).unwrap_err()));
        // Two scopes that are not host leaves keep today's rule.
        let direct = witness(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)], false);
        assert!(unknown_topology(direct.exclude(&build, true).unwrap_err()));
    }

    #[test]
    fn a_host_leaf_is_kept_in_the_ledger_with_its_kind() {
        let plain = serde_json::to_string(&state()).unwrap();
        assert!(!plain.contains("host"), "{plain}");
        let back: Witness = serde_json::from_str(&plain).unwrap();
        assert_eq!(back, state());
        let host = leaf(vec![at(1, 2, 1), at(1, 31, 1)]);
        let back: Witness = serde_json::from_str(&serde_json::to_string(&host).unwrap()).unwrap();
        assert_eq!(back, host);
    }

    #[test]
    fn a_host_leaf_refuses_unstable_file_systems_and_overlayfs() {
        use nix::sys::statfs::FsType;
        let refused = [
            (0x4d44, "vfat/msdos"),
            (0x2011_BAB0, "exfat"),
            (0xFF53_4D42, "cifs"),
            (0x517B, "smb"),
            (0xFE53_4D42, "smb2"),
            (0x5346_544E, "ntfs"),
            (0x7366_746E, "ntfs3"),
            (0x6573_5546, "fuse"),
            (0x794c_7630, "overlayfs"),
        ];
        for (magic, name) in refused {
            let error = host_filesystem_refusal(FsType(magic)).unwrap();
            assert!(matches!(error, SandboxError::BoundaryUnavailable(_)));
            assert!(
                error.to_string().contains(&format!(
                    "filesystem {name} is not supported (names and identities are not stable)"
                )),
                "{error}"
            );
        }
        // ext4, xfs, btrfs, tmpfs, zfs, f2fs and nfs are allowed.
        for magic in [
            0xEF53,
            0x5846_5342,
            0x9123_683E,
            0x0102_1994,
            0x2FC1_2FC1,
            0xF2F5_2010,
            0x6969,
        ] {
            assert!(
                host_filesystem_refusal(FsType(magic)).is_none(),
                "{magic:#x}"
            );
        }
    }
}
