//! At most one `folders` and one `files` device (F3, F8): preconnected
//! endpoints and lanes, never a host path.
//!
//! R8: on macOS only [`ExactFds`] (the frame) and [`Export`] are built until
//! agents A (handoff) and C2 (`TreeViewFs`) bring the rest there.
#[cfg(sealed_vmm_abi)]
use super::{MountSpec, ReceivedGrants, unsupported};
#[cfg(sealed_vmm_abi)]
use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
use iii_filesystem::DynFileSystem;
#[cfg(sealed_vmm_abi)]
use iii_filesystem::TreeViewFs;
#[cfg(sealed_vmm_abi)]
use iii_supervisor::sealed_gate::{FOLDERS_TAG, VM_WORKER_ID};
use std::os::fd::RawFd;
#[cfg(sealed_vmm_abi)]
use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
};

/// The exact files' lanes and modes; the guest paths stay in the gate plan.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::cli::sealed_vm) struct ExactFds {
    pub(in crate::cli::sealed_vm) channels: [RawFd; 2],
    pub(in crate::cli::sealed_vm) generation: [u8; 32],
    pub(in crate::cli::sealed_vm) read_only: Vec<bool>,
}

#[cfg(sealed_vmm_abi)]
#[derive(Default)]
pub(in crate::cli::sealed_vm) struct GrantPlan {
    pub(in crate::cli::sealed_vm) specs: Vec<MountSpec>,
    pub(in crate::cli::sealed_vm) exact: Option<ExactFds>,
    /// The folder proxy's one TreeFs stream.
    pub(in crate::cli::sealed_vm) folders: Option<RawFd>,
    pub(in crate::cli::sealed_vm) keep: Vec<OwnedFd>,
}
#[cfg(sealed_vmm_abi)]
impl GrantPlan {
    /// Only what the plan authorized, in its order: every folder (entries
    /// `0..K` of `folders`), then every exact file (entries `0..N` of
    /// `files`), each slot in its own mode.
    pub(in crate::cli::sealed_vm) fn prepare(
        folders: &[FolderSlot],
        slots: &[ExactSlot],
        received: ReceivedGrants,
    ) -> io::Result<Self> {
        let mut plan = Self::default();
        let planned = match received {
            ReceivedGrants::Files(files)
                if files.is_empty() && folders.is_empty() && slots.is_empty() =>
            {
                return Ok(plan);
            }
            ReceivedGrants::Mediated(grants) => grants.planned(folders, slots)?,
            ReceivedGrants::Files(_) => {
                return Err(unsupported(
                    "sealed grants differ from authorized boot plan",
                ));
            }
        };
        plan.specs = planned.specs;
        if let Some(stream) = planned.folders {
            plan.folders = Some(stream.as_raw_fd());
            plan.keep.push(OwnedFd::from(stream));
        }
        if let Some(view) = planned.files {
            let (control, bytes) = view.channels;
            plan.exact = Some(ExactFds {
                channels: [control.as_raw_fd(), bytes.as_raw_fd()],
                generation: view.generation,
                read_only: view.slots.iter().map(|s| s.read_only).collect(),
            });
            plan.keep
                .extend([OwnedFd::from(control), OwnedFd::from(bytes)]);
        }
        Ok(plan)
    }
}

#[cfg(sealed_vmm_abi)]
/// The boot owner's own copy of the exact lanes (close-on-exec, never in
/// `keep`), held with its end proof: the VMM's exit does not end the lanes.
pub(in crate::cli::sealed_vm) fn exact_lanes(
    received: &ReceivedGrants,
) -> io::Result<Option<(UnixStream, UnixStream)>> {
    let ReceivedGrants::Mediated(grants) = received else {
        return Ok(None);
    };
    grants
        .files
        .as_ref()
        .map(|view| Ok((view.channels.0.try_clone()?, view.channels.1.try_clone()?)))
        .transpose()
}

#[cfg_attr(
    not(sealed_vmm_abi),
    allow(dead_code, reason = "R8: the macOS VMM's exports come with agent C2")
)]
pub(in crate::cli::sealed_vm) type Export = (String, Box<dyn DynFileSystem + Send + Sync>);

#[cfg(sealed_vmm_abi)]
/// Called after confinement. The view greets the proxy (`HELLO`) first: a
/// closed or revoked proxy is no device. virtiofs checks modes in the guest,
/// so every object reports the guest worker as its owner.
pub(in crate::cli::sealed_vm) fn folders_export(stream: UnixStream) -> io::Result<Export> {
    let view = TreeViewFs::new(stream)?.owned_by(VM_WORKER_ID, VM_WORKER_ID);
    Ok((FOLDERS_TAG.into(), Box::new(view)))
}
