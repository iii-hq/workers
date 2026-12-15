// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One private adapter connection, one attempt, one lease. Neither the control
//! protocol nor the filtered read endpoint can provision the host authority.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::store::HostAuthority;
use super::{ReadAttempt, ReadOffer};

mod activation;
pub(super) mod frame;
mod inheritance;
mod manager;
pub(super) mod mounted;
#[cfg(test)]
mod tests;
mod transfer;
pub(crate) use transfer::check_pair as check_view_socket;

pub(super) const HANDSHAKE: Duration = Duration::from_secs(5);

/// Caller must have received this private socket from its trusted launcher.
/// This exchange checks correlation; it does NOT authenticate an arbitrary peer.
/// Keep `control` alive on the trusted side for the lifetime of the result.
pub(crate) fn request_view(
    control: &UnixStream,
    attempt: &ReadAttempt,
) -> io::Result<(ReadOffer, UnixStream)> {
    transfer::check_pair(control)?;
    let end = Instant::now() + HANDSHAKE;
    frame::write(control, attempt, end)?;
    let offer: ReadOffer = frame::read(control, end)?;
    offer.check_attempt(attempt)?;
    control.set_read_timeout(Some(frame::remaining(end)?))?;
    let view = transfer::receive(control)?;
    frame::write_bytes(control, b"A", end)?;
    frame::expect(control, b'K', end)?;
    Ok((offer, view))
}

/// Blocking; the dedicated issuer thread/process retains the real lease and
/// serves *nothing else* on this socket. Returning means revocation was tried;
/// callers must treat any error as failed setup/teardown, never readiness.
pub(crate) fn serve_one(authority: &HostAuthority, stream: UnixStream) -> io::Result<()> {
    if let Some(admin) = activation::EXEC_LIFELINE.get() {
        return inheritance::supervised(admin.try_clone()?, stream, |s| {
            session(s, |a| authority.authorize(a))
        });
    }
    session(stream, |a| authority.authorize(a))
}

fn session(
    stream: UnixStream,
    authorize: impl FnOnce(&ReadAttempt) -> io::Result<super::store::Lease>,
) -> io::Result<()> {
    transfer::check_pair(&stream)?;
    let end = Instant::now() + HANDSHAKE;
    let attempt: ReadAttempt = frame::read(&stream, end)?;
    let lease = authorize(&attempt)?;
    let session = (|| {
        let offer = lease.offer();
        offer.check_attempt(&attempt)?;
        let view = lease.open_view()?;
        frame::write(&stream, offer, end)?;
        transfer::send(&stream, &view)?;
        drop(view);
        frame::expect(&stream, b'A', end)?;
        frame::write_bytes(&stream, b"K", end)?;
        // No publication/admin commands, renewal, or second request. The only
        // valid lifetime signal is EOF. Fail closed on unrelated bytes or I/O.
        stream.set_read_timeout(None)?;
        let mut byte = [0];
        match (&stream).read(&mut byte)? {
            0 => Ok(()),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "extra lease command",
            )),
        }
    })();
    // In particular, no `?` between authorization and here bypasses revoke.
    // A drain failure must not be hidden by an earlier protocol error.
    lease.revoke()?;
    session
}

/// Dedicated, single-use manager child. No tracing, engine, config or runtime.
pub(crate) fn run_inherited() -> io::Result<()> {
    activation::run()
}
