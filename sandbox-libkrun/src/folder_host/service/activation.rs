// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::io;
use std::num::NonZeroU64;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;
use std::time::Instant;

use super::mounted;
use serde::{Deserialize, Serialize};

use super::{HANDSHAKE, frame, inheritance};
use crate::folder_host::store::Owner;
use crate::sealed::handoff::packet;
use crate::wire::SealRun;

/// Cancellation only, not authorization. Installed exactly once by the hidden
/// exec, before Owner::issue starts the one server thread. No environment or
/// optional authority constructor; in-process owners have no exec lifeline.
pub(super) static EXEC_LIFELINE: OnceLock<UnixStream> = OnceLock::new();

#[derive(Serialize)]
struct ActivationRecord {
    issuer_pid: libc::pid_t,
    control_cookie: NonZeroU64,
}

pub(super) fn run() -> io::Result<()> {
    let inheritance::Inherited { admin, delivery } = inheritance::Inherited::take()?;
    let end = Instant::now() + HANDSHAKE;
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Start {
        Manager(super::manager::Start),
        Mounted(mounted::DeploymentRequest),
        Logical(SealRun),
    }
    let start: Start = frame::read(&admin, end)?;
    if let Start::Manager(start) = start {
        return super::manager::run(start, admin, delivery);
    }
    admin.set_read_timeout(Some(frame::remaining(end)?))?;
    let mut tag = [0];
    let (n, files) = packet::receive(&admin, &mut tag)?;
    let [scratch] = <[_; 1]>::try_from(files).map_err(|_| io::ErrorKind::InvalidData)?;
    if n != 1 || !scratch.metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let run = match (start, tag[0]) {
        (Start::Mounted(request), b'P') => match request.mode {
            mounted::Mode::MountedPublisher => return mounted::serve(admin, delivery, scratch),
        },
        (Start::Logical(run), b'S') => run,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    // Only the store provisions new, initially empty data. Scratch is never
    // an input folder or an identity asserted to be eligible by the launcher.
    let owner = Owner::provision(&scratch)?;
    drop(scratch);
    EXEC_LIFELINE
        .set(admin)
        .map_err(|_| io::Error::other("already activated"))?;
    let (_enrollment, adapter, activation, issuer) = owner.issue(run, owner.generation()?)?;
    let delivered = (|| {
        let record = ActivationRecord {
            issuer_pid: activation.issuer_pid,
            control_cookie: activation.control_cookie,
        };
        frame::write(&delivery, &record, Instant::now() + HANDSHAKE)?;
        // No enrollment nonce or trusted pin evidence in this response. The
        // adapter must independently construct its attempt from a live grant.
        packet::send(&delivery, b"C", &[adapter.as_raw_fd()])
    })();
    // Even on transfer failure the issuer observes control loss. Do not keep
    // a duplicate that masks adapter death; wait for revoke and the real task.
    drop(adapter);
    drop(delivery);
    issuer
        .join()
        .map_err(|_| io::Error::other("issuer panicked"))??;
    delivered
}
