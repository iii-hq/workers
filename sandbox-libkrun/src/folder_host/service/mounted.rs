// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Mounted-only private manager protocol. No mount labels or directory rights on control.

use super::{HANDSHAKE, frame, inheritance, session};
use crate::folder_host::{
    PinId,
    client::Activation,
    store::{self, MountedOwner},
};
use crate::sealed::handoff::packet;
use crate::wire::SealRun;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read};
use std::num::NonZeroU64;
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::path::Path;
use std::time::Instant;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::folder_host) struct DeploymentRequest {
    pub mode: Mode,
}
#[derive(Serialize, Deserialize)]
pub(in crate::folder_host) enum Mode {
    #[serde(rename = "mounted-publisher-v1")]
    MountedPublisher,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::folder_host) struct Placement {
    pub name: String,
    pub project: PinId,
    pub folder: PinId,
    pub generation: NonZeroU64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::folder_host) struct Enroll {
    pub run: SealRun,
    pub generation: NonZeroU64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::folder_host) struct Receipt {
    pub activation: Activation,
    pub run: SealRun,
    pub placement: Placement,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(in crate::folder_host) enum Admission {
    Placement(Placement),
    Refused(ProjectRefusal),
}
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::folder_host) enum ProjectRefusal {
    ProjectModeMismatch,
    /// A non-root unmount could not find the folder: it would stay mounted.
    UnmountUnavailable,
}

/// Refusals that need no mount, state or helper process.
fn refusal(project: &File, mtab: &Path) -> io::Result<Option<ProjectRefusal>> {
    use std::os::unix::fs::MetadataExt;
    // Necessary, never sufficient: the store still verifies the complete profile.
    if project.metadata()?.mode() & 0o7777 != 0o711 {
        return Ok(Some(ProjectRefusal::ProjectModeMismatch));
    }
    if !store::unmount_ready(mtab) {
        return Ok(Some(ProjectRefusal::UnmountUnavailable));
    }
    Ok(None)
}

pub(super) fn serve(admin: UnixStream, delivery: UnixStream, project: File) -> io::Result<()> {
    if let Some(refused) = refusal(&project, Path::new(store::MTAB))? {
        frame::write(&delivery, &refused, Instant::now() + HANDSHAKE)?;
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut owner = MountedOwner::provision(&project)
        .map_err(|e| io::Error::new(e.kind(), format!("mounted publisher unavailable: {e}")))?;
    let result = deployed(&mut owner, admin, delivery);
    // A zero issuer exit is the parent's teardown receipt: do not hide a failed
    // reader drain, teardown of the mounted publisher, or child reap in Drop.
    owner.initiate_revocation()?;
    result
}

fn deployed(owner: &mut MountedOwner, admin: UnixStream, delivery: UnixStream) -> io::Result<()> {
    let (name, project, folder, generation) = owner.placement()?;
    let placement = Placement {
        name,
        project,
        folder,
        generation,
    };
    frame::write(&delivery, &placement, Instant::now() + HANDSHAKE)?;
    // The publisher is already deployed. Waiting idle for one reserved run is not
    // part of the handshake. Parent loss interrupts this wait; partial frames time out.
    admin.set_read_timeout(None)?;
    let mut start = [0];
    (&admin).read_exact(&mut start)?;
    if start != *b"E" {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let end = Instant::now() + HANDSHAKE;
    let Enroll { run, generation } = frame::read(&admin, end)?;
    if generation != placement.generation {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let grant = owner.enroll(run.clone(), generation)?;
    let (control, issuer, activation) = crate::folder_host::client::new_pair()?;
    frame::write(
        &delivery,
        &Receipt {
            activation,
            run,
            placement,
        },
        end,
    )?;
    packet::send(&delivery, b"C", &[control.as_raw_fd()])?;
    drop(control);
    drop(delivery);
    inheritance::supervised(admin, issuer, |s| session(s, |a| grant.authorize(a)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn refuses_before_mounting_when_a_non_root_unmount_cannot_work() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        std::fs::create_dir(&project)?;
        let file = |mode| -> io::Result<File> {
            std::fs::set_permissions(&project, std::fs::Permissions::from_mode(mode))?;
            File::open(&project)
        };
        let linked = dir.path().join("mtab");
        symlink("/proc/self/mounts", &linked)?;
        let missing = dir.path().join("missing");
        let dangling = dir.path().join("dangling");
        symlink(&missing, &dangling)?;
        // A readable static copy: it cannot list a mount made after it.
        let copied = dir.path().join("copied");
        std::fs::write(&copied, std::fs::read("/proc/self/mounts")?)?;
        for good in [linked.as_path(), Path::new("/proc/self/mounts")] {
            assert_eq!(refusal(&file(0o711)?, good)?, None);
        }
        for bad in [
            &missing,
            &dangling,
            &copied,
            dir.path(),
            Path::new("/proc/self"),
        ] {
            assert_eq!(
                refusal(&file(0o711)?, bad)?,
                Some(ProjectRefusal::UnmountUnavailable)
            );
        }
        // The mode check keeps its place and wording.
        assert_eq!(
            refusal(&file(0o700)?, &missing)?,
            Some(ProjectRefusal::ProjectModeMismatch)
        );
        // SAFETY: credential getter without arguments.
        if unsafe { libc::geteuid() } != 0 {
            let unreadable = dir.path().join("unreadable");
            std::fs::write(&unreadable, b"")?;
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000))?;
            assert_eq!(
                refusal(&file(0o711)?, &unreadable)?,
                Some(ProjectRefusal::UnmountUnavailable)
            );
        }
        Ok(())
    }
}
