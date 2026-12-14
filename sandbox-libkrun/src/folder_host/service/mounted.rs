// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Mounted-only private manager protocol. No mount labels or directory rights on control.

use super::{HANDSHAKE, frame, inheritance, session};
use crate::folder_host::{PinId, client::Activation, store::MountedOwner};
use crate::sealed::handoff::packet;
use crate::wire::SealRun;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read};
use std::num::NonZeroU64;
use std::os::{fd::AsRawFd, unix::net::UnixStream};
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
#[derive(Serialize, Deserialize)]
pub(in crate::folder_host) enum ProjectRefusal {
    ProjectModeMismatch,
}

pub(super) fn serve(admin: UnixStream, delivery: UnixStream, project: File) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // Necessary, never sufficient: the store still verifies the complete profile.
    if project.metadata()?.mode() & 0o7777 != 0o711 {
        frame::write(
            &delivery,
            &ProjectRefusal::ProjectModeMismatch,
            Instant::now() + HANDSHAKE,
        )?;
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
