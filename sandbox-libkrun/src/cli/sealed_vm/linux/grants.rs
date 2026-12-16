//! At most one `folders` and one `files` device (F3, F8): preconnected
//! endpoints and lanes, never a host path.
use super::{MountSpec, ReceivedGrants, unsupported};
use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
use iii_filesystem::{DynFileSystem, FolderSetFs, LiveViewFs};
use iii_supervisor::sealed_gate::FOLDERS_TAG;
use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
};

/// The exact files' lanes and modes; the guest paths stay in the gate plan.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExactFds {
    pub(super) channels: [RawFd; 2],
    pub(super) generation: [u8; 32],
    pub(super) read_only: Vec<bool>,
}

/// One issuer endpoint per read-only folder, in plan order.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FolderFds {
    pub(super) fds: Vec<RawFd>,
}

#[derive(Default)]
pub(super) struct GrantPlan {
    pub(super) specs: Vec<MountSpec>,
    pub(super) exact: Option<ExactFds>,
    pub(super) folders: Option<FolderFds>,
    pub(super) keep: Vec<OwnedFd>,
}
impl GrantPlan {
    /// Only what the plan authorized, in its order: every folder (entries
    /// `0..K` of `folders`), then every exact file (entries `0..N` of
    /// `files`), each slot in its own mode.
    pub(super) fn prepare(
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
        if !planned.folders.is_empty() {
            plan.folders = Some(FolderFds {
                fds: planned.folders.iter().map(AsRawFd::as_raw_fd).collect(),
            });
            plan.keep
                .extend(planned.folders.into_iter().map(OwnedFd::from));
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

pub(super) type Export = (String, Box<dyn DynFileSystem + Send + Sync>);

/// Called after confinement. The same admission as the jail's view: a closed
/// or revoked service cannot be installed merely because its fd is a stream.
pub(super) fn folders_export(endpoints: Vec<UnixStream>) -> io::Result<Export> {
    let views = endpoints
        .into_iter()
        .map(LiveViewFs::connect)
        .collect::<io::Result<Vec<_>>>()?;
    Ok((FOLDERS_TAG.into(), Box::new(FolderSetFs::new(views)?)))
}
