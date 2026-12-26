// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The sealed workload's own stdout and stderr: one pipe per run, whose only
//! writers are the workload side (the VMM's `iii.output` port, or the jail's
//! fd 1). The boot owner copies it, byte for byte, to its own stdout, which
//! the adapter pumps into the run's console log (`worker::logs`), as for an
//! unsealed worker. Its own lines stay on its stderr.
//!
//! These bytes are the workload's: nothing parses them, and they never reach
//! the control stream, the refusal journal or the final page. A reader of
//! `worker::logs` holds the project token or the run's own scoped token. The
//! seal already opens `engine::log::*` to the workload, so this adds no reach.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::mpsc;
use std::time::Duration;

/// How long the end of a run waits for the last bytes after its reap.
pub(crate) const DRAIN_WAIT: Duration = Duration::from_secs(2);

/// A running copy; [`Relay::finish`] waits for its end, bounded.
pub(crate) struct Relay(mpsc::Receiver<()>);

/// A close-on-exec pipe: the read end stays here, the write end goes to the
/// workload side. macOS has no `pipe2`: the facade makes it under `FD_LOCK`.
pub(crate) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    #[cfg(target_os = "linux")]
    {
        nix::unistd::pipe2(nix::fcntl::OFlag::O_CLOEXEC).map_err(io::Error::from)
    }
    #[cfg(not(target_os = "linux"))]
    {
        crate::sealed::platform::pipe()
    }
}

impl Relay {
    /// Copy `read` to this process's stdout until every writer closed it.
    /// Start it before the spawn and fail the start when it fails: with no
    /// reader, the workload's first write gets EPIPE (the jail) or never
    /// completes (the VMM's console retries it).
    pub(crate) fn start(read: OwnedFd) -> io::Result<Self> {
        // A raw descriptor: no line buffer holds a partial last line.
        let stdout = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        Self::start_into(read, stdout)
    }

    pub(crate) fn start_into(read: OwnedFd, sink: impl Write + Send + 'static) -> io::Result<Self> {
        let (done, ended) = mpsc::channel();
        std::thread::Builder::new()
            .name("sealed-output".into())
            .spawn(move || {
                copy(File::from(read), sink);
                let _ = done.send(());
            })?;
        Ok(Self(ended))
    }

    /// Wait, at most `wait`, for the copy to reach the end of the pipe. Call
    /// it after the reap: the run's writers are gone, so the end is near.
    /// False: the end did not come in time, and the log can miss the last
    /// bytes; the boot owner says so on its own stderr.
    pub(crate) fn finish(self, wait: Duration) -> bool {
        let ended = self.0.recv_timeout(wait).is_ok();
        if !ended {
            let _ = writeln!(
                io::stderr(),
                "sealed output: the copy did not end within {} s; the log can miss the last lines",
                wait.as_secs()
            );
        }
        ended
    }
}

/// Copy until EOF or a read error. After a write error it keeps reading and
/// drops the bytes: a closed or full log never stops the workload's writes.
fn copy(mut from: impl Read, mut to: impl Write) {
    let mut buf = vec![0; 64 * 1024];
    let mut open = true;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        if open && to.write_all(&buf[..n]).and_then(|()| to.flush()).is_err() {
            open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn every_byte_reaches_the_log_in_order_and_the_end_is_seen() {
        let (read, write) = pipe().unwrap();
        let sink = Sink::default();
        let relay = Relay::start_into(read, sink.clone()).unwrap();
        let mut w = File::from(write);
        w.write_all(b"out 1\nerr: Permission denied (os error 13)\npartial")
            .unwrap();
        drop(w);
        assert!(relay.finish(Duration::from_secs(10)), "the end of the pipe");
        assert_eq!(
            sink.0.lock().unwrap().as_slice(),
            b"out 1\nerr: Permission denied (os error 13)\npartial"
        );
    }

    #[test]
    fn a_broken_log_still_drains_the_pipe() {
        let (read, write) = pipe().unwrap();
        let relay = Relay::start_into(read, Broken).unwrap();
        let mut w = File::from(write);
        // More than a pipe holds: a writer blocks unless the copy keeps reading.
        let chunk = vec![b'x'; 1024 * 1024];
        for _ in 0..4 {
            w.write_all(&chunk).unwrap();
        }
        drop(w);
        assert!(relay.finish(Duration::from_secs(10)));
    }

    #[test]
    fn finish_is_bounded_while_a_writer_lives() {
        let (read, write) = pipe().unwrap();
        let relay = Relay::start_into(read, Sink::default()).unwrap();
        let started = std::time::Instant::now();
        assert!(!relay.finish(Duration::from_millis(50)));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(write);
    }

    #[test]
    fn the_pipe_is_close_on_exec() {
        let (read, write) = pipe().unwrap();
        for fd in [&read, &write] {
            let flags = nix::fcntl::fcntl(fd, nix::fcntl::FcntlArg::F_GETFD).unwrap();
            assert_ne!(flags & libc::FD_CLOEXEC, 0);
        }
    }
}
