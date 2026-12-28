// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Client for the mediated byte lane, NOT a DynFileSystem implementation. The
//! pinned VMM's positional-file callbacks cannot be treated as sequential I/O.
use iii_filesystem::GrantMode;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{Arc, Mutex},
};

fn errno(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}
fn invalid() -> io::Error {
    errno(libc::EPROTO)
}
struct Wire {
    control: File,
    data: File,
    seq: u64,
}
impl Wire {
    /// A broken client ends both lanes for every copy, not only its own: the
    /// boot owner's copy (held until its end proof) must not hide the break.
    fn break_off(self) {
        for lane in [&self.control, &self.data] {
            // SAFETY: shutdown only changes the state of a live socket.
            unsafe { libc::shutdown(lane.as_raw_fd(), libc::SHUT_RDWR) };
            // macOS: SHUT_RDWR fails (ENOTCONN) and shuts nothing once the
            // read side is shut (the peer's EOF); SHUT_WR alone still works.
            #[cfg(target_os = "macos")]
            // SAFETY: as above.
            unsafe {
                libc::shutdown(lane.as_raw_fd(), libc::SHUT_WR)
            };
        }
    }
    /// The owner's hello (`host::HELLO`): every slot's mode. Another
    /// generation is a protocol error; another slot count is no grant of
    /// this view (EACCES).
    fn hello(&mut self, generation: &[u8; 32], count: usize) -> io::Result<Vec<GrantMode>> {
        let mut head = [0; 44];
        self.control.read_exact(&mut head)?;
        if head[..4] != super::host::HELLO[..] || head[4..36] != generation[..] {
            return Err(invalid());
        }
        if u64::from_le_bytes(head[36..].try_into().unwrap()) != count as u64 {
            return Err(errno(libc::EACCES));
        }
        let mut access = vec![0; count];
        self.control.read_exact(&mut access)?;
        access
            .into_iter()
            .map(|a| match a {
                0 => Ok(GrantMode::ReadOnly),
                2 => Ok(GrantMode::ReadWrite),
                _ => Err(invalid()),
            })
            .collect()
    }
    fn reply(&mut self, generation: &[u8; 32]) -> io::Result<io::Result<u64>> {
        let mut frame = [0; 56];
        self.control.read_exact(&mut frame)?;
        let word = |at| u64::from_le_bytes(frame[at..at + 8].try_into().unwrap());
        if &frame[..32] != generation || word(32) != self.seq {
            return Err(invalid());
        }
        let status = i32::try_from(word(40)).map_err(|_| invalid())?;
        Ok(if status == 0 {
            Ok(word(48))
        } else {
            if word(48) != 0 {
                return Err(invalid());
            }
            Err(errno(status))
        })
    }
}

// Completion travels on the control lane, not as payload framing. A regular
// file can shrink while being read; the host need not predict or buffer its
// actual contents. A single outstanding request prevents interleaving.
struct ReadBody<'a> {
    wire: &'a mut Wire,
    generation: &'a [u8; 32],
    max: u64,
    received: u64,
    end: Option<u64>,
    operation_error: Option<io::Error>,
}
impl Read for ReadBody<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.end == Some(self.received) {
                return Ok(0);
            }
            let mut fds = [
                libc::pollfd {
                    fd: if self.end.is_none() {
                        self.wire.control.as_raw_fd()
                    } else {
                        -1
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: if self.received < self.end.unwrap_or(self.max) {
                        self.wire.data.as_raw_fd()
                    } else {
                        -1
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: the two descriptors are held by the exclusively borrowed wire.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if fds[0].revents != 0 {
                let n = match self.wire.reply(self.generation)? {
                    Ok(n) => n,
                    Err(e) if self.received == 0 => {
                        // The terminal record follows all payload writes. Recheck
                        // after decoding it, including when max == 0.
                        // macOS has no POLLRDHUP; an end is POLLIN (and POLLHUP).
                        #[cfg(target_os = "linux")]
                        let events = libc::POLLIN | libc::POLLRDHUP;
                        #[cfg(target_os = "macos")]
                        let events = libc::POLLIN;
                        let mut data = libc::pollfd {
                            fd: self.wire.data.as_raw_fd(),
                            events,
                            revents: 0,
                        };
                        // SAFETY: the exclusively borrowed wire owns this descriptor.
                        if unsafe { libc::poll(&mut data, 1, 0) } != 0 {
                            return Err(invalid());
                        }
                        self.operation_error = Some(e);
                        self.end = Some(0);
                        return Ok(0);
                    }
                    Err(_) => return Err(invalid()),
                };
                if n < self.received || n > self.max {
                    return Err(invalid());
                }
                self.end = Some(n);
                continue;
            }
            if fds[1].revents != 0 {
                let available = self.end.unwrap_or(self.max) - self.received;
                let len = available.min(buf.len() as u64) as usize;
                let n = self.wire.data.read(&mut buf[..len])?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.received += n as u64;
                return Ok(n);
            }
        }
    }
}

pub(crate) struct Client {
    generation: [u8; 32],
    wire: Mutex<Option<Wire>>,
    modes: Vec<GrantMode>,
}
impl Client {
    /// `modes` from the trusted manifest: the owner's hello must state
    /// exactly these (EACCES otherwise). Only the sealed VMM uses it.
    #[cfg(any(sealed_vmm_abi, sealed_hvf, test))]
    pub(crate) fn new(
        generation: [u8; 32],
        lanes: (UnixStream, UnixStream),
        modes: Vec<GrantMode>,
    ) -> io::Result<Arc<Self>> {
        let (wire, granted) = Self::open(generation, lanes, modes.len())?;
        if granted != modes {
            return Err(errno(libc::EACCES));
        }
        // The owner says nothing more until the first request: anything
        // queued after its hello, or a hang-up, is no lane.
        #[cfg(target_os = "linux")]
        iii_filesystem::require_idle(wire.control.as_raw_fd())?;
        #[cfg(target_os = "macos")]
        require_idle(wire.control.as_raw_fd())?;
        Ok(Self::with(generation, wire, modes))
    }
    /// `count` slots, each in the mode the owner's hello states: the jail's
    /// files helper, which gets no mode list in argv.
    pub(crate) fn from_owner(
        generation: [u8; 32],
        lanes: (UnixStream, UnixStream),
        count: usize,
    ) -> io::Result<Arc<Self>> {
        let (wire, modes) = Self::open(generation, lanes, count)?;
        Ok(Self::with(generation, wire, modes))
    }
    fn open(
        generation: [u8; 32],
        (control, data): (UnixStream, UnixStream),
        count: usize,
    ) -> io::Result<(Wire, Vec<GrantMode>)> {
        // Ownership conversions only: File uses POSIX read/write on the validated lanes.
        let mut wire = Wire {
            control: File::from(OwnedFd::from(control)),
            data: File::from(OwnedFd::from(data)),
            seq: 0,
        };
        let modes = wire.hello(&generation, count)?;
        Ok((wire, modes))
    }
    fn with(generation: [u8; 32], wire: Wire, modes: Vec<GrantMode>) -> Arc<Self> {
        Arc::new(Self {
            generation,
            modes,
            wire: Mutex::new(Some(wire)),
        })
    }
    /// The number of slots, from the trusted manifest.
    pub(super) fn len(&self) -> usize {
        self.modes.len()
    }
    pub(crate) fn slot(self: &Arc<Self>, index: usize) -> io::Result<Slot> {
        let mode = *self.modes.get(index).ok_or_else(|| errno(libc::EINVAL))?;
        Ok(Slot {
            client: self.clone(),
            index: index as u64,
            mode,
        })
    }
}

pub(crate) struct Slot {
    client: Arc<Client>,
    index: u64,
    mode: GrantMode,
}
impl Slot {
    fn request<T>(
        &self,
        op: u64,
        handle: u64,
        offset: u64,
        size: u64,
        flags: u64,
        finish: impl FnOnce(&mut Wire, u64) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut guard = self.client.wire.lock().map_err(|p| {
            if let Some(wire) = p.into_inner().take() {
                wire.break_off();
            }
            errno(libc::EIO)
        })?;
        let wire = guard.as_mut().ok_or_else(|| errno(libc::EIO))?;
        let result: io::Result<io::Result<T>> = (|| {
            wire.seq = wire
                .seq
                .checked_add(1)
                .ok_or_else(|| errno(libc::EOVERFLOW))?;
            let mut frame = [0; 88];
            frame[..32].copy_from_slice(&self.client.generation);
            for (to, word) in frame[32..]
                .chunks_exact_mut(8)
                .zip([wire.seq, op, self.index, handle, offset, size, flags])
            {
                to.copy_from_slice(&word.to_le_bytes());
            }
            wire.control.write_all(&frame)?;
            match wire.reply(&self.client.generation)? {
                Err(e) => Ok(Err(e)),
                Ok(n) => finish(wire, n).map(Ok),
            }
        })();
        if result.is_err() {
            if let Some(wire) = guard.take() {
                wire.break_off();
            }
            return Err(errno(libc::EIO));
        }
        result?
    }
    pub(super) fn read_only(&self) -> bool {
        self.mode == GrantMode::ReadOnly
    }
    pub(crate) fn size(&self) -> io::Result<u64> {
        let access = if self.read_only() { 0 } else { 2 };
        self.request(1, 0, 0, 0, access, |_, n| Ok(n))
    }
    pub(crate) fn open(&self, flags: u32) -> io::Result<u64> {
        if self.mode == GrantMode::ReadOnly && (flags & 3 != 0 || flags & 0x200 != 0) {
            return Err(errno(libc::EROFS));
        }
        self.request(2, 0, 0, 0, flags.into(), |_, h| {
            if h != 0 { Ok(h) } else { Err(invalid()) }
        })
    }
    fn range(handle: u64, offset: u64, len: u64) -> io::Result<()> {
        if handle == 0 {
            return Err(errno(libc::EBADF));
        }
        offset
            .checked_add(len)
            .filter(|&n| n <= i64::MAX as u64)
            .map(|_| ())
            .ok_or_else(|| errno(libc::EOVERFLOW))
    }
    pub(crate) fn read_into<W: Write + ?Sized>(
        &self,
        handle: u64,
        offset: u64,
        len: u64,
        target: &mut W,
    ) -> io::Result<u64> {
        Self::range(handle, offset, len)?;
        self.request(3, handle, offset, len, 0, |wire, ready| {
            if ready != 0 {
                return Err(invalid());
            }
            let mut body = ReadBody {
                wire,
                generation: &self.client.generation,
                max: len,
                received: 0,
                end: None,
                operation_error: None,
            };
            let n = io::copy(&mut body, target)?;
            Ok(body.operation_error.map_or(Ok(n), Err))
        })?
    }
    pub(crate) fn write_from<R: Read + ?Sized>(
        &self,
        handle: u64,
        offset: u64,
        len: u64,
        source: &mut R,
    ) -> io::Result<u64> {
        if self.mode == GrantMode::ReadOnly {
            return Err(errno(libc::EROFS));
        }
        Self::range(handle, offset, len)?;
        self.request(4, handle, offset, len, 0, |wire, ready| {
            if ready != 0 {
                return Err(invalid());
            }
            if io::copy(&mut source.take(len), &mut wire.data)? != len {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let count = wire.reply(&self.client.generation)?;
            if matches!(count,Ok(n) if n>len) {
                return Err(invalid());
            }
            Ok(count)
        })?
    }
    pub(crate) fn release(&self, handle: u64) -> io::Result<()> {
        self.request(5, handle, 0, 0, 0, Self::done)
    }
    /// Sets the size, by a handle that may write or (`None`) by name. The
    /// owner decides.
    pub(crate) fn truncate(&self, handle: Option<u64>, size: u64) -> io::Result<()> {
        if handle == Some(0) {
            return Err(errno(libc::EBADF));
        }
        self.request(6, handle.unwrap_or(0), size, 0, 0, Self::done)
    }
    /// Returns once the host file is on its disk, or with the host's error.
    pub(crate) fn sync(&self, handle: u64, data_only: bool) -> io::Result<()> {
        self.request(7, handle, 0, 0, data_only.into(), Self::done)
    }
    fn done(_: &mut Wire, value: u64) -> io::Result<()> {
        if value == 0 { Ok(()) } else { Err(invalid()) }
    }
}

/// `iii_filesystem::require_idle` on macOS (R8): no bytes and no end queued.
/// No POLLRDHUP there; an end reads as POLLIN (and POLLHUP).
#[cfg(all(target_os = "macos", any(sealed_hvf, test)))]
pub(crate) fn require_idle(fd: std::os::fd::RawFd) -> io::Result<()> {
    let mut ready = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live pollfd, inspected without blocking or consuming data.
    match unsafe { libc::poll(&mut ready, 1, 0) } {
        0 => Ok(()),
        -1 => Err(io::Error::last_os_error()),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "grant channel is not idle before installation",
        )),
    }
}
