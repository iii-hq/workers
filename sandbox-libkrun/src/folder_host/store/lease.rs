// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::{Publisher, ReadOffer, denied, lock};
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

struct Running {
    peer: Option<UnixStream>,
    interrupt: UnixStream,
    worker: JoinHandle<io::Result<()>>,
}

pub(super) struct Serving {
    closed: Arc<AtomicBool>,
    drain_failed: AtomicBool,
    operation_error: std::sync::OnceLock<io::ErrorKind>,
    running: Mutex<Option<Running>>,
}

impl Serving {
    pub(super) fn start(publisher: Publisher) -> io::Result<Arc<Self>> {
        Self::with_proof(publisher, None)
    }
    pub(super) fn with_proof(
        publisher: Publisher,
        proof: Option<Arc<super::session::Proof>>,
    ) -> io::Result<Arc<Self>> {
        let (socket, peer) = UnixStream::pair()?;
        let interrupt = socket.try_clone()?;
        let closed = Arc::new(AtomicBool::new(false));
        let mut reader = publisher.reader(closed.clone());
        reader.proof = proof;
        let worker = thread::Builder::new()
            .name("iii-note-reader".into())
            .spawn(move || iii_filesystem::serve_flat_read(socket, reader))?;
        Ok(Arc::new(Self {
            closed,
            drain_failed: AtomicBool::new(false),
            operation_error: Default::default(),
            running: Mutex::new(Some(Running {
                peer: Some(peer),
                interrupt,
                worker,
            })),
        }))
    }

    pub(super) fn stop(&self) -> io::Result<()> {
        self.drain()?
    }

    // Only the outer result proves interruption and a non-panicking join.
    pub(super) fn drain(&self) -> io::Result<io::Result<()>> {
        self.closed.store(true, Ordering::Release);
        // Keep this lock THROUGH join: a concurrent second revoke cannot report
        // completion while an earlier operation or its reply is still running.
        let mut guard = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(running) = guard.take() {
            self.drain_failed.store(true, Ordering::Release);
            let interrupted = running.interrupt.shutdown(Shutdown::Both);
            drop(running.peer);
            let result = running
                .worker
                .join()
                .map_err(|_| io::Error::other("live-dir-v1: reader panicked"))?;
            interrupted?;
            // Shutdown deliberately interrupts incomplete frames and replies.
            match result {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::UnexpectedEof
                    ) => {}
                Err(e) => {
                    let _ = self.operation_error.set(e.kind());
                }
                Ok(()) => {}
            }
            self.drain_failed.store(false, Ordering::Release);
        }
        if self.drain_failed.load(Ordering::Acquire) {
            return Err(denied("reader drain was not confirmed"));
        }
        Ok(self
            .operation_error
            .get()
            .map_or(Ok(()), |kind| Err((*kind).into())))
    }
}

pub(in crate::folder_host) struct Lease {
    offer: ReadOffer,
    serving: Arc<Serving>,
}
impl Lease {
    pub(super) fn new(offer: ReadOffer, serving: Arc<Serving>) -> Self {
        Self { offer, serving }
    }
    pub(in crate::folder_host) fn offer(&self) -> &ReadOffer {
        &self.offer
    }
    pub(in crate::folder_host) fn open_view(&self) -> io::Result<UnixStream> {
        let mut running = lock(&self.serving.running)?;
        if self.serving.closed.load(Ordering::Acquire) {
            return Err(denied("live-dir-v1: revoked lease"));
        }
        running
            .as_mut()
            .and_then(|r| r.peer.take())
            .ok_or_else(|| denied("live-dir-v1: view already consumed"))
    }
    pub(in crate::folder_host) fn revoke(&self) -> io::Result<()> {
        self.serving.stop()
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.revoke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;

    #[test]
    fn joined_operation_error_is_not_a_failed_drain_but_panic_is() {
        for panic in [false, true] {
            let (interrupt, peer) = UnixStream::pair().unwrap();
            let serving = Serving {
                closed: Default::default(),
                drain_failed: Default::default(),
                operation_error: Default::default(),
                running: Mutex::new(Some(Running {
                    peer: Some(peer),
                    interrupt,
                    worker: thread::spawn(move || {
                        assert!(!panic, "injected reader panic");
                        Err(io::ErrorKind::TimedOut.into())
                    }),
                })),
            };
            for _ in 0..2 {
                if panic {
                    assert!(serving.drain().is_err());
                } else {
                    assert_eq!(
                        serving.drain().unwrap().unwrap_err().kind(),
                        io::ErrorKind::TimedOut
                    );
                }
                assert!(serving.stop().is_err());
            }
        }
    }

    #[test]
    fn revoke_joins_a_server_mid_reply_without_reader_cooperation() {
        let data = Publisher::default();
        for i in 0..256 {
            data.create(format!("{i:0255}").as_bytes()).unwrap();
        }
        let serving = Serving::start(data).unwrap();
        let mut peer = {
            let mut guard = serving.running.lock().unwrap();
            let running = guard.as_mut().unwrap();
            let bytes: libc::c_int = 1024;
            // SAFETY: live socket and correctly sized SO_SNDBUF input.
            assert_eq!(
                unsafe {
                    libc::setsockopt(
                        running.interrupt.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_SNDBUF,
                        (&raw const bytes).cast(),
                        size_of_val(&bytes) as _,
                    )
                },
                0
            );
            running.peer.take().unwrap()
        };
        // A 67 KiB reply cannot fit in this socket's send buffer. Receiving
        // its header proves the actual server admitted the operation.
        peer.write_all(&[1]).unwrap();
        let mut header = [0; 3];
        peer.read_exact(&mut header).unwrap();
        assert_eq!(header, [0, 1, 0]);
        thread::scope(|s| {
            let other = s.spawn(|| serving.stop());
            serving.stop().unwrap();
            other.join().unwrap().unwrap();
        });
        assert!(serving.running.lock().unwrap().is_none());
        assert!(peer.write_all(&[1]).is_err());
    }
}
