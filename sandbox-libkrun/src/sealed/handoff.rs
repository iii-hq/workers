// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A private, one-shot grant transfer, not a readiness signal. The supervisor creates a
//! fresh pair per start. Only trusted boot code receives descriptors; it must install
//! host-side access and reserved-state policy before using `control` to report readiness.
//! Neither a directory fd nor CLOEXEC confines code running in the same process: never
//! give the worker this channel, its manifest, or the host descriptors (including by fork).
// R8: the macOS callers (the boot owner's receive, the manager's FRV3/EFM1
// send) land with agents B1 and C2; the integration (gate G3) removes this.
#![cfg_attr(sealed_hvf, allow(dead_code))]

#[cfg(any(target_os = "linux", sealed_hvf))]
use std::fs::File;
use std::io::{self, Cursor};
use std::os::fd::{AsFd, AsRawFd, RawFd};
#[cfg(any(target_os = "linux", sealed_hvf))]
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixDatagram, UnixStream};
#[cfg(any(target_os = "linux", sealed_hvf))]
use std::time::Duration;

use super::manifest::MountSlot;
use super::mounts::PinnedMountSet;
#[cfg(any(target_os = "linux", sealed_hvf))]
use crate::wire::SealMountKind;
use nix::fcntl::{FcntlArg, fcntl};

#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod exact;
mod exec;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod filtered;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod packet;
#[cfg(all(test, target_os = "linux"))]
mod tests;

/// A private stream of one end of a socketpair (a TreeFs or exact-file
/// lane): `AF_UNIX`, `SOCK_STREAM`, no name on either end.
#[cfg(target_os = "linux")]
use crate::folder_host::service::check_view_socket;
#[cfg(sealed_hvf)]
fn check_view_socket(s: &UnixStream) -> io::Result<()> {
    // macOS has no `SO_DOMAIN`: `local_addr` and `peer_addr` refuse a
    // socket that is not `AF_UNIX`.
    let mut kind: libc::c_int = 0;
    let mut size = size_of_val(&kind) as libc::socklen_t;
    // SAFETY: `s` is live; `kind` and `size` are sized, writable outputs.
    let rc = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &mut size,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if size as usize != size_of_val(&kind)
        || kind != libc::SOCK_STREAM
        || !s.local_addr()?.is_unnamed()
        || !s.peer_addr()?.is_unnamed()
    {
        return Err(invalid("not a private stream"));
    }
    Ok(())
}

// Private transport limits, not public admission guarantees. One datagram is the entire
// set, so there is no partial commit, multi-packet timeout reset or EOF ambiguity.
const MAX_MOUNTS: usize = 64;
const MAX_BYTES: usize = 16 * 1024;
const MAGIC: &[u8; 4] = b"MFD1";
const HEADER: usize = MAGIC.len() + 1;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(not(any(target_os = "linux", sealed_hvf)))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic private mount descriptor handoff unavailable",
    )
}

/// One end of each of two different socketpairs. `control` carries the readiness/lifecycle
/// stream; `mounts` carries one SCM_RIGHTS datagram. No listen/connect, names or tokens.
pub(crate) struct Endpoints {
    pub(crate) control: UnixStream,
    pub(crate) mounts: UnixDatagram,
}

/// Only the child bundle can be attached to a boot command.
pub(crate) struct BootEndpoints(Endpoints);

/// Returns (parent, trusted boot child), all CLOEXEC. Linux: atomic
/// (`SOCK_CLOEXEC`, and `MSG_CMSG_CLOEXEC` on receive). macOS has neither:
/// each descriptor is made, then marked close-on-exec, under the one
/// process-wide descriptor lock that every spawn of the daemon takes too
/// (`platform::fd_lock`, P40 WEAKER).
pub(crate) fn private_pair() -> io::Result<(Endpoints, BootEndpoints)> {
    #[cfg(target_os = "linux")]
    let ((control, child_control), (mounts, child_mounts)) =
        (UnixStream::pair()?, UnixDatagram::pair()?);
    #[cfg(sealed_hvf)]
    let ((control, child_control), (mounts, child_mounts)) = (
        super::platform::stream_pair()?,
        super::platform::datagram_pair()?,
    );
    #[cfg(any(target_os = "linux", sealed_hvf))]
    return Ok((
        Endpoints { control, mounts },
        BootEndpoints(Endpoints {
            control: child_control,
            mounts: child_mounts,
        }),
    ));
    #[cfg(not(any(target_os = "linux", sealed_hvf)))]
    Err(unsupported())
}

/// Derived only from admission pins. No project root, parent directories, reserved-state
/// fds, host paths, environment or authority tokens are serialized. Sender keeps its pins.
pub(crate) fn send_mounts(socket: UnixDatagram, set: &PinnedMountSet) -> io::Result<()> {
    let pins = set.mounts();
    if pins.len() > MAX_MOUNTS {
        return Err(invalid("too many sealed mount slots"));
    }
    let slots: Vec<_> = pins.iter().map(MountSlot::from).collect();
    let fds: Vec<RawFd> = pins.iter().map(|p| p.as_fd().as_raw_fd()).collect();
    let mut data = vec![0; MAX_BYTES];
    data[..4].copy_from_slice(MAGIC);
    data[4] = slots.len() as u8;
    let mut out = Cursor::new(&mut data[HEADER..]);
    serde_json::to_writer(&mut out, &slots)
        .map_err(|_| invalid("mount manifest exceeds packet budget"))?;
    let len = HEADER + out.position() as usize;
    #[cfg(any(target_os = "linux", sealed_hvf))]
    return packet::send(&socket, &data[..len], &fds);
    #[cfg(not(any(target_os = "linux", sealed_hvf)))]
    {
        let _ = (socket, len, fds);
        Err(unsupported())
    }
}

/// Validated pair for a trusted backend. Policy travels with the open object; never
/// translate its guest name or its identity back to a host pathname.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) struct ReceivedMount {
    file: File,
    slot: MountSlot,
}

#[cfg(any(target_os = "linux", sealed_hvf))]
impl ReceivedMount {
    // No backend mounts a received raw file; the boot owners refuse them.
    #[allow(dead_code)]
    pub(crate) fn file(&self) -> &File {
        &self.file
    }
    pub(crate) fn slot(&self) -> &MountSlot {
        &self.slot
    }
}

#[cfg(any(target_os = "linux", sealed_hvf))]
fn validate(file: File, slot: MountSlot) -> io::Result<ReceivedMount> {
    let stat = file.metadata()?;
    let access = fcntl(&file, FcntlArg::F_GETFL)?;
    let kind_ok = match slot.kind {
        SealMountKind::Directory => stat.is_dir(),
        SealMountKind::File => stat.is_file(),
    };
    // Directories are always opened O_RDONLY: slot.read_only is a backend enforcement
    // obligation, not something the directory open mode can prove.
    let mode = if slot.kind == SealMountKind::File && !slot.read_only {
        libc::O_RDWR
    } else {
        libc::O_RDONLY
    };
    #[cfg(target_os = "linux")]
    if access & libc::O_PATH != 0 {
        return Err(invalid("path-only mount descriptor"));
    }
    if !kind_ok
        || (stat.dev(), stat.ino()) != (slot.device, slot.inode)
        || access & libc::O_ACCMODE != mode
    {
        return Err(invalid("mount descriptor does not match slot"));
    }
    Ok(ReceivedMount { file, slot })
}

/// The type is chosen by the independently received boot plan. Do not decode a
/// missing or failed filtered grant as an empty or ordinary file grant.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) enum ReceivedGrants {
    Files(Vec<ReceivedMount>),
    Mediated(MediatedGrants),
}

/// Every mediated grant of one run: `FRV3` (one TreeFs stream for every
/// folder), then `EFM1` (exact files). At least one of the two is present.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) struct MediatedGrants {
    pub(crate) folders: Option<UnixStream>,
    pub(crate) files: Option<exact::View>,
}

/// The gate's slots of a run's mediated grants and what serves them (R3),
/// the same on the VM and the jail.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) struct Planned {
    /// Every folder entry (`folders`, `0..K`), then every file entry
    /// (`files`, `0..N`), each in its own mode.
    pub(crate) specs: Vec<iii_supervisor::sealed_gate::MountSpec>,
    /// The folder proxy's TreeFs stream, bound to the plan's folders.
    pub(crate) folders: Option<UnixStream>,
    pub(crate) files: Option<exact::View>,
}

#[cfg(any(target_os = "linux", sealed_hvf))]
impl MediatedGrants {
    /// Only what the boot plan authorized, in its order. At least one grant.
    pub(crate) fn planned(
        self,
        folders: &[super::boot_plan::FolderSlot],
        files: &[super::boot_plan::ExactSlot],
    ) -> io::Result<Planned> {
        use iii_supervisor::sealed_gate::{FILES_TAG, FOLDERS_TAG, MountSpec};
        let differs = || invalid("sealed grants differ from authorized boot plan");
        let entry = |i: usize| u32::try_from(i).map_err(|_| differs());
        // The stream came with FRV3, bound to these folders and modes.
        match (folders.is_empty(), &self.folders, &self.files) {
            (_, None, None) | (true, Some(_), _) | (false, None, _) => return Err(differs()),
            _ => (),
        }
        let mut specs = Vec::with_capacity(folders.len() + files.len());
        for (j, slot) in folders.iter().enumerate() {
            specs.push(MountSpec {
                tag: FOLDERS_TAG.into(),
                guest_path: slot.guest_path.clone(),
                file: false,
                read_only: slot.read_only,
                entry: Some(entry(j)?),
            });
        }
        let files = match (files, self.files) {
            ([], None) => None,
            ([_, ..], Some(view)) if view.slots == files => {
                for (i, slot) in files.iter().enumerate() {
                    specs.push(MountSpec {
                        tag: FILES_TAG.into(),
                        guest_path: slot.guest_path.clone(),
                        file: true,
                        read_only: slot.read_only,
                        entry: Some(entry(i)?),
                    });
                }
                Some(view)
            }
            _ => return Err(differs()),
        };
        Ok(Planned {
            specs,
            folders: self.folders,
            files,
        })
    }
}

/// Every grant of one run, in the frozen order (R5): `FRV3` if the plan has
/// folders, then `EFM1` if it has exact files; `MFD1` only if it has neither.
/// The plan chooses the packets: a mediated grant is never read as ordinary
/// file grants, and a VM run takes no external file descriptor. Blocking.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) fn receive_grants(
    socket: UnixDatagram,
    run: &crate::wire::SealRun,
    folders: &[super::boot_plan::FolderSlot],
    files: Vec<super::boot_plan::ExactSlot>,
    selected: crate::wire::SealBoundary,
) -> io::Result<ReceivedGrants> {
    if folders.is_empty() && files.is_empty() {
        let files = receive_mounts(socket)?;
        if selected == crate::wire::SealBoundary::Vm && !files.is_empty() {
            return Err(invalid("external file descriptors are not VM grants"));
        }
        return Ok(ReceivedGrants::Files(files));
    }
    let folders = if folders.is_empty() {
        None
    } else {
        Some(filtered::receive_tree(&socket, run, folders)?)
    };
    let files = if files.is_empty() {
        None
    } else {
        Some(exact::receive(&socket, run, files)?)
    };
    Ok(ReceivedGrants::Mediated(MediatedGrants { folders, files }))
}

/// Blocking, bounded operation for trusted boot (not an async executor thread). Caller
/// must abort the start on error. Consumes the socket even if the packet is malformed.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) fn receive_mounts(socket: UnixDatagram) -> io::Result<Vec<ReceivedMount>> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut data = vec![0; MAX_BYTES];
    let (len, files) = packet::receive(&socket, &mut data)?;
    if len < HEADER
        || &data[..4] != MAGIC
        || usize::from(data[4]) != files.len()
        || files.len() > MAX_MOUNTS
    {
        return Err(invalid("invalid mount handoff header or descriptor count"));
    }
    let slots: Vec<MountSlot> = serde_json::from_slice(&data[HEADER..len])
        .map_err(|_| invalid("invalid mount manifest"))?;
    if slots.len() != files.len() {
        return Err(invalid("manifest slot count mismatch"));
    }
    files
        .into_iter()
        .zip(slots)
        .map(|(file, slot)| validate(file, slot))
        .collect()
}
