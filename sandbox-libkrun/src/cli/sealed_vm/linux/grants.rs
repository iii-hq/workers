//! The read-view lane has exactly one preconnected endpoint, not a host path.
use super::{MountSpec, ReceivedGrants, unsupported};
use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
use crate::sealed::handoff::MediatedGrants;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExactFds {
    pub(super) channels: [RawFd; 2],
    pub(super) generation: [u8; 32],
    pub(super) slots: Vec<ExactSlot>,
}
use iii_filesystem::{DynFileSystem, LiveViewFs};
use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
};

const VIEW_TAG: &str = "grant0";

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FilteredFd {
    pub(super) fd: RawFd,
}

#[derive(Default)]
pub(super) struct GrantPlan {
    pub(super) specs: Vec<MountSpec>,
    pub(super) exact: Option<ExactFds>,
    pub(super) filtered: Option<FilteredFd>,
    pub(super) keep: Vec<OwnedFd>,
}
impl GrantPlan {
    // TODO(B): one `folders` and one `files` device for any mix (F8); A and C
    // supply the two exports. Until then: one folder alone, or files alone.
    pub(super) fn prepare(
        folders: &[FolderSlot],
        slots: &[ExactSlot],
        received: ReceivedGrants,
    ) -> io::Result<Self> {
        let mut plan = Self::default();
        let received = match received {
            ReceivedGrants::Files(files) if files.is_empty() => None,
            ReceivedGrants::Files(_) => {
                return Err(unsupported(
                    "sealed grants differ from authorized boot plan",
                ));
            }
            ReceivedGrants::Mediated(MediatedGrants { mut folders, files }) => {
                if folders.len() > 1 {
                    return Err(unsupported("more than one sealed VM folder"));
                }
                Some((folders.pop(), files))
            }
        };
        match (folders, slots, received) {
            ([], [], None) => (),
            ([], [_, ..], Some((None, Some(view)))) if slots == view.slots => {
                let (control, bytes) = view.channels;
                for (i, slot) in slots.iter().enumerate() {
                    plan.specs.push(MountSpec {
                        tag: format!("grant{i}"),
                        guest_path: slot.guest_path.clone(),
                        file: true,
                        read_only: slot.read_only,
                        entry: None,
                    });
                }
                plan.exact = Some(ExactFds {
                    channels: [control.as_raw_fd(), bytes.as_raw_fd()],
                    generation: view.generation,
                    slots: view.slots,
                });
                plan.keep
                    .extend([OwnedFd::from(control), OwnedFd::from(bytes)]);
            }
            ([expected], [], Some((Some(view), None))) => {
                // ReadView is constructed only by the checked run/path handoff.
                let (guest_path, socket) = view.into_parts();
                if guest_path != expected.guest_path {
                    return Err(unsupported(
                        "filtered grant destination differs from boot plan",
                    ));
                }
                plan.specs.push(MountSpec {
                    tag: VIEW_TAG.into(),
                    guest_path,
                    file: false,
                    read_only: true,
                    entry: None,
                });
                plan.filtered = Some(FilteredFd {
                    fd: socket.as_raw_fd(),
                });
                plan.keep.push(socket.into());
            }
            _ => {
                return Err(unsupported(
                    "sealed grants differ from authorized boot plan",
                ));
            }
        }
        Ok(plan)
    }
}

pub(super) type Export = (String, Box<dyn DynFileSystem + Send + Sync>);

/// Called after confinement. The same admission as the jail's view: a closed
/// or revoked service cannot be installed merely because its fd is a stream.
pub(super) fn filtered_export(socket: UnixStream) -> io::Result<Export> {
    Ok((VIEW_TAG.into(), Box::new(LiveViewFs::connect(socket)?)))
}
