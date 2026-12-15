//! The read-view lane has exactly one preconnected endpoint, not a host path.
use super::{MountSpec, ReceivedGrants, unsupported};
use crate::sealed::boot_plan::ExactSlot;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExactFds {
    pub(super) channels: [RawFd; 2],
    pub(super) generation: [u8; 32],
    pub(super) slots: Vec<ExactSlot>,
}
use iii_filesystem::{Context, DynFileSystem, LiveViewFs};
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
    pub(super) fn prepare(
        expected: Option<&str>,
        slots: &[ExactSlot],
        received: ReceivedGrants,
    ) -> io::Result<Self> {
        let mut plan = Self::default();
        match (expected, slots, received) {
            (None, [], ReceivedGrants::Files(files)) if files.is_empty() => (),
            (None, [_, ..], ReceivedGrants::Mediated(view)) if slots == view.slots => {
                let (control, bytes) = view.channels;
                for (i, slot) in slots.iter().enumerate() {
                    plan.specs.push(MountSpec {
                        tag: format!("grant{i}"),
                        guest_path: slot.guest_path.clone(),
                        file: true,
                        read_only: slot.read_only,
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
            (Some(expected), [], ReceivedGrants::Filtered(view)) => {
                // ReadView is constructed only by the checked run/path handoff.
                let (guest_path, socket) = view.into_parts();
                if guest_path != expected {
                    return Err(unsupported(
                        "filtered grant destination differs from boot plan",
                    ));
                }
                plan.specs.push(MountSpec {
                    tag: VIEW_TAG.into(),
                    guest_path,
                    file: false,
                    read_only: true,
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

/// Called after confinement. Probe the synthetic root via the bounded read protocol:
/// a closed or revoked service cannot be installed merely because its fd is a stream.
pub(super) fn require_idle(fd: RawFd) -> io::Result<()> {
    // The protocol is request/reply. Before the first request neither bytes
    // nor EOF are valid; a queued stale reply must not satisfy the root probe.
    let mut ready = libc::pollfd {
        fd,
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one live pollfd, inspected without blocking or consuming data.
    match unsafe { libc::poll(&mut ready, 1, 0) } {
        0 => (),
        -1 => return Err(io::Error::last_os_error()),
        _ => {
            return Err(unsupported("grant channel is not idle before installation"));
        }
    }
    Ok(())
}

pub(super) fn filtered_export(socket: UnixStream) -> io::Result<Export> {
    require_idle(socket.as_raw_fd())?;
    let fs = LiveViewFs::from_endpoint(socket);
    fs.getattr(
        Context {
            uid: 0,
            gid: 0,
            pid: 0,
        },
        1,
        None,
    )?;
    Ok((VIEW_TAG.into(), Box::new(fs)))
}
