use super::{DirectReader, NamespaceAuthority, Shutdown, UnixStream, io, pair};
use crate::live_read::revoke::{Revocable, Revoker};
use std::fs::File;
use std::thread::{self, JoinHandle};

/// Host only. Never inherited by the VMM. Explicit shutdown consumes the
/// supervisor and reports service failures; drop is also fail-closed.
pub(crate) struct Control {
    revoke: Revoker,
    socket: UnixStream,
    worker: Option<JoinHandle<io::Result<()>>>,
}
impl Control {
    fn stop(&mut self) -> io::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let interrupted = self.socket.shutdown(Shutdown::Both);
        self.revoke.revoke();
        let served = worker
            .join()
            .map_err(|_| io::Error::other("live reader panicked"))?;
        interrupted.and(served)
    }
    pub(crate) fn shutdown(mut self) -> io::Result<()> {
        self.stop()
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Only the peer socket may be handed off. The caller still needs an
/// authenticated launch/handoff and consumer supervision before integration.
impl Control {
    pub(crate) fn prepare<A: NamespaceAuthority + Send + 'static>(
        root: File,
        authority: A,
    ) -> io::Result<(Control, UnixStream)> {
        let (authority, revoke) = Revocable::new(authority);
        let (service, client) = pair(DirectReader::new(root, authority)?)?;
        let socket = service.socket.try_clone()?;
        let worker = thread::Builder::new()
            .name("live-read".into())
            .spawn(move || service.serve())?;
        Ok((
            Control {
                revoke,
                socket,
                worker: Some(worker),
            },
            client.0,
        ))
    }
}
