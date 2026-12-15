// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Supervisor activation only. Worker input cannot select a socket, its issuer,
//! or its activation record. Linux SO_PEERCRED on a socketpair describes its
//! *creator*, not whoever happens to hold its far end after descriptor passing.

use super::{PinId, ReadAttempt, ReadOffer, service};
use crate::wire::SealRun;
use std::fs::File;
use std::path::Path;
mod deployment;
use deployment::{Deployment, Issuer};
use nix::fcntl::{FcntlArg, fcntl};
use std::io;
use std::net::Shutdown;
use std::num::NonZeroU64;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

fn denied(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

/// Independent record from the trusted activating component. The issuer itself
/// creates a new unnamed pair, retains the far end exclusively for `serve_one`,
/// and delivers only the matching control end to the manager. The record must
/// arrive as trusted launch configuration, never be reconstructed from an input fd.
/// A cookie is kernel socket identity, not a secret or proof of trusted issuance.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Activation {
    pub(super) issuer_pid: libc::pid_t,
    pub(super) control_cookie: NonZeroU64,
}

type IssuedPair = (
    UnixStream,
    Activation,
    std::thread::JoinHandle<io::Result<()>>,
);

/// Host-side activation primitive. Only the trusted issuer receives the far end;
/// its concrete authority, not the possession of this socket, decides eligibility.
/// A launcher holds the task for teardown and hands the other end and activation
/// record to trusted adapter initialization through its private launch mechanism.
pub(super) fn issue(authority: Arc<super::store::HostAuthority>) -> io::Result<IssuedPair> {
    let (control, issuer, record) = new_pair()?;
    let task = std::thread::Builder::new()
        .name("iii-folder-issuer".into())
        .spawn(move || service::serve_one(&authority, issuer))?;
    Ok((control, record, task))
}

pub(super) fn new_pair() -> io::Result<(UnixStream, UnixStream, Activation)> {
    let (control, issuer) = UnixStream::pair()?;
    let (_, control_cookie) = provenance(&control)?;
    Ok((
        control,
        issuer,
        Activation {
            issuer_pid: std::process::id() as _,
            control_cookie,
        },
    ))
}

#[derive(Clone)]
pub(crate) struct InstalledProvider(Arc<Mutex<Option<UnixStream>>>);

impl InstalledProvider {
    /// Called at trusted manager initialization only. No listener, fd-number scan,
    /// self-reported path, or UID-only inference. The exact checked fd remains owned.
    pub(crate) fn inherited(control: UnixStream, expected: Activation) -> io::Result<Self> {
        let mismatch = || denied("live-dir-v1: provider activation mismatch");
        let (pid, cookie) = provenance(&control).map_err(|_| mismatch())?;
        if expected.issuer_pid <= 0
            || pid != expected.issuer_pid
            || cookie != expected.control_cookie
        {
            return Err(mismatch());
        }
        Ok(Self(Arc::new(Mutex::new(Some(control)))))
    }

    pub(crate) fn claim(&self) -> io::Result<PendingRead> {
        let stream = self
            .0
            .lock()
            .map_err(|_| denied("live-dir-v1: provider activation unavailable"))?
            .take()
            .ok_or_else(|| denied("live-dir-v1: provider activation already consumed"))?;
        Ok(PendingRead {
            stream,
            owner: None,
        })
    }
}

/// The production variant can only be produced by starting our own explicit child.
#[derive(Clone)]
pub(crate) struct Enrollment(Arc<Mutex<Option<Deployed>>>);
pub(crate) struct Deployed(Source);
enum Source {
    Mounted(Deployment),
    #[cfg(test)]
    Fixture(
        InstalledProvider,
        ReadAttempt,
        NonZeroU64,
        Option<std::thread::JoinHandle<io::Result<()>>>,
    ),
}
impl Enrollment {
    pub(crate) fn deploy(project: &File) -> io::Result<(Self, String)> {
        let deployment = Deployment::start(project)?;
        let name = deployment.name().to_owned();
        Ok((
            Self(Arc::new(Mutex::new(Some(Deployed(Source::Mounted(
                deployment,
            )))))),
            name,
        ))
    }
    #[cfg(test)]
    pub(crate) fn new(
        peer: InstalledProvider,
        expected: ReadAttempt,
        generation: NonZeroU64,
    ) -> Self {
        Self(Arc::new(Mutex::new(Some(Deployed(Source::Fixture(
            peer, expected, generation, None,
        ))))))
    }
    #[cfg(test)]
    pub(crate) fn fixture(
        expected: ReadAttempt,
        generation: NonZeroU64,
        serve: impl FnOnce(UnixStream) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let (control, issuer, record) = new_pair()?;
        let peer = InstalledProvider::inherited(control, record)?;
        let task = std::thread::Builder::new().spawn(move || serve(issuer))?;
        Ok(Self(Arc::new(Mutex::new(Some(Deployed(Source::Fixture(
            peer,
            expected,
            generation,
            Some(task),
        )))))))
    }
    pub(crate) fn claim(&self) -> io::Result<Deployed> {
        self.0
            .lock()
            .map_err(|_| denied("publisher unavailable"))?
            .take()
            .ok_or_else(|| denied("publisher enrollment already consumed"))
    }
}
impl Deployed {
    pub(crate) fn matches_name(&self, name: &Path) -> bool {
        match &self.0 {
            Source::Mounted(d) => name.as_os_str() == std::ffi::OsStr::new(d.name()),
            #[cfg(test)]
            Source::Fixture(..) => true,
        }
    }
    pub(crate) fn cancellation(&self) -> io::Result<CancelRead> {
        let socket = match &self.0 {
            Source::Mounted(d) => d.cancel_socket()?,
            #[cfg(test)]
            Source::Fixture(p, ..) => {
                p.0.lock()
                    .unwrap()
                    .as_ref()
                    .ok_or(io::ErrorKind::NotConnected)?
                    .try_clone()?
            }
        };
        Ok(CancelRead(Some(socket)))
    }
    pub(crate) fn obtain(
        self,
        run: SealRun,
        project: PinId,
        folder: PinId,
    ) -> io::Result<ConfirmedRead> {
        #[cfg(test)]
        let mut fixture_task = None;
        let (pending, generation) = match self.0 {
            Source::Mounted(d) => d.enroll(&run, project, folder)?,
            #[cfg(test)]
            Source::Fixture(peer, binding, generation, task)
                if binding.run == run && binding.project == project && binding.folder == folder =>
            {
                fixture_task = task;
                (peer.claim()?, generation)
            }
            #[cfg(test)]
            Source::Fixture(..) => {
                return Err(denied(
                    "live-dir-v1: provider enrollment does not match pinned run",
                ));
            }
        };
        let grant = pending
            .obtain(ReadAttempt::fresh(run, project, folder))?
            .at_generation(generation)?;
        #[cfg(test)]
        let grant = {
            let mut grant = grant;
            grant.fixture_task = fixture_task;
            grant
        };
        Ok(grant)
    }
}
pub(crate) struct PendingRead {
    stream: UnixStream,
    owner: Option<Issuer>,
}
pub(crate) struct CancelRead(Option<UnixStream>);
impl CancelRead {
    pub(crate) fn disarm(mut self) {
        self.0.take();
    }
}
impl Drop for CancelRead {
    fn drop(&mut self) {
        if let Some(s) = self.0.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}
impl PendingRead {
    fn obtain(self, attempt: ReadAttempt) -> io::Result<ConfirmedRead> {
        let mut grant = obtain(self.stream, attempt)?;
        grant.owner = self.owner;
        Ok(grant)
    }
}

fn provenance(socket: &UnixStream) -> io::Result<(libc::pid_t, NonZeroU64)> {
    // Only used with the exact Linux option/type pairs below; never interpret
    // short or failed getsockopt output as initialized credentials or identity.
    fn option<const N: usize>(socket: &UnixStream, name: i32) -> io::Result<[u8; N]> {
        let mut out = [0; N];
        let mut len = N as libc::socklen_t;
        // SAFETY: the kernel has exactly `len` writable bytes in a live plain value.
        if unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                name,
                out.as_mut_ptr().cast(),
                &mut len,
            )
        } != 0
            || len as usize != N
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(out)
    }
    if !socket.local_addr()?.is_unnamed()
        || !socket.peer_addr()?.is_unnamed()
        || i32::from_ne_bytes(option(socket, libc::SO_DOMAIN)?) != libc::AF_UNIX
        || i32::from_ne_bytes(option(socket, libc::SO_TYPE)?) != libc::SOCK_STREAM
        || fcntl(socket, FcntlArg::F_GETFD)? & libc::FD_CLOEXEC == 0
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let credentials = option::<{ size_of::<libc::ucred>() }>(socket, libc::SO_PEERCRED)?;
    let start = std::mem::offset_of!(libc::ucred, pid);
    let pid = libc::pid_t::from_ne_bytes(
        credentials[start..start + size_of::<libc::pid_t>()]
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidData)?,
    );
    let cookie = NonZeroU64::new(u64::from_ne_bytes(option(socket, libc::SO_COOKIE)?))
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok((pid, cookie))
}

/// On the private idle sockets no byte (even an extra acknowledgement) is valid.
/// This is a point-in-time check, not a substitute for enforcement on every read.
fn idle(socket: &UnixStream) -> bool {
    let mut b = 0_u8;
    // SAFETY: one live writable byte, non-consuming read on the owned socket.
    let rc = unsafe {
        libc::recv(
            socket.as_raw_fd(),
            std::ptr::from_mut(&mut b).cast(),
            1,
            libc::MSG_DONTWAIT | libc::MSG_PEEK,
        )
    };
    rc < 0 && io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock
}

#[must_use]
pub(crate) struct ConfirmedRead {
    control: UnixStream,
    view: UnixStream,
    offer: ReadOffer,
    owner: Option<Issuer>,
    #[cfg(test)]
    fixture_task: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl ConfirmedRead {
    pub(crate) fn at_generation(self, expected: NonZeroU64) -> io::Result<Self> {
        if self.offer.generation != expected {
            return Err(denied("live-dir-v1: stale provider generation"));
        }
        Ok(self)
    }
    /// Only this endpoint may eventually be passed to a qualified consumer. Keep
    /// the lease owner on the trusted side through stop and reap, never send control.
    pub(crate) fn endpoint_for(&self, run: &SealRun) -> io::Result<&UnixStream> {
        if &self.offer.attempt.run != run || !idle(&self.control) || !idle(&self.view) {
            return Err(denied("live-dir-v1: verified endpoint lost before handoff"));
        }
        Ok(&self.view)
    }
    /// This pollable descriptor reports loss without reading or duplicating either
    /// protocol socket. Data pending on the filtered stream is normal, not a failure.
    pub(crate) fn loss_signal(&self) -> io::Result<File> {
        use std::os::fd::FromRawFd;
        // SAFETY: successful creation returns a fresh descriptor owned only here.
        let raw = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let signal = unsafe { File::from_raw_fd(raw) };
        for (socket, events) in [
            (&self.control, libc::EPOLLIN | libc::EPOLLRDHUP),
            (&self.view, libc::EPOLLRDHUP),
        ] {
            let mut event = libc::epoll_event {
                events: events as _,
                u64: 0,
            };
            // SAFETY: both fds and the event are live. HUP/ERR are always reported.
            if unsafe { libc::epoll_ctl(raw, libc::EPOLL_CTL_ADD, socket.as_raw_fd(), &mut event) }
                < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(signal)
    }

    pub(crate) fn invalidate(&self) -> io::Result<()> {
        let view = self.view.shutdown(Shutdown::Both);
        let control = self.control.shutdown(Shutdown::Both);
        view.and(control)
    }
    pub(crate) async fn revoke(&mut self) -> io::Result<()> {
        self.invalidate()?;
        #[cfg(test)]
        if let Some(task) = self.fixture_task.take() {
            return tokio::task::spawn_blocking(move || {
                task.join()
                    .map_err(|_| io::Error::other("fixture issuer panicked"))?
            })
            .await?;
        }
        self.owner
            .as_mut()
            .ok_or(io::ErrorKind::NotConnected)?
            .drained()
            .await
    }
    #[cfg(test)]
    fn view(&self) -> &UnixStream {
        &self.view
    }
}

impl Drop for ConfirmedRead {
    fn drop(&mut self) {
        // Invalidate duplicates of our endpoint as well. Control EOF instructs the
        // issuer to close admission and drain; EOF is not a positive teardown receipt.
        let _ = self.invalidate();
    }
}

/// Kept private so no call site can bypass consuming an authenticated activation.
fn obtain(stream: UnixStream, attempt: ReadAttempt) -> io::Result<ConfirmedRead> {
    let (offer, view) = service::request_view(&stream, &attempt).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => {
            denied("live-dir-v1: provider offer does not match the read attempt")
        }
        io::ErrorKind::InvalidData => denied("live-dir-v1: invalid provider receipt or descriptor"),
        _ => denied("live-dir-v1: provider unavailable or grant not confirmed"),
    })?;
    // The issuer attests the *meaning* of the endpoint. Type/CLOEXEC/connectedness
    // alone would never prove filtering. Reject a duplicate of the control socket.
    let identity =
        |s| provenance(s).map_err(|_| denied("live-dir-v1: invalid private view endpoint"));
    let (issuer, control_cookie) = identity(&stream)?;
    let (view_creator, view_cookie) = identity(&view)?;
    if issuer != view_creator || control_cookie == view_cookie || !idle(&stream) || !idle(&view) {
        return Err(denied("live-dir-v1: inactive or duplicate folder endpoint"));
    }
    Ok(ConfirmedRead {
        control: stream,
        view,
        offer,
        owner: None,
        #[cfg(test)]
        fixture_task: None,
    })
}

#[cfg(test)]
mod tests;
