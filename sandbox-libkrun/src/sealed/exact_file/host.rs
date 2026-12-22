// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::sqlite::{ends_with_super_journal, makes_super_journal, settle_cut_write};
use futures::StreamExt;
use iii_filesystem::{EXACT_FILE_OPEN_FLAGS, GrantMode};
use iii_sdk::{InputStream, OutputStream};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::AsRawFd,
        unix::{fs::FileExt, net::UnixStream},
    },
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use tokio::io::AsyncReadExt;

/// A journal write is held whole; no FUSE write is longer (`MAX_BUFFER_SIZE`
/// of the server).
const MAX_JOURNAL_WRITE: u64 = 1 << 20;
const ERR: fn(i32) -> io::Error = io::Error::from_raw_os_error;
type Slots = Vec<(File, GrantMode)>;
type Ended = Box<dyn Fn() -> bool + Send + Sync>;

struct Channels {
    ctrl: UnixStream,
    bytes: UnixStream,
    closed: AtomicBool,
    admission: Mutex<()>,
    failure: tokio::sync::watch::Sender<bool>,
    // The peer's own proof of an orderly end, read when the lanes end.
    ended: std::sync::OnceLock<Ended>,
    // macOS: the boot owner's END frame came (`end.rs`).
    #[cfg(target_os = "macos")]
    proved: Arc<AtomicBool>,
}
impl Channels {
    // Subscribe only to terminal events: SDK payload never wakes this waiter.
    fn disconnected(&self, timeout: i32) -> io::Result<bool> {
        self.hangups(timeout).map(|r| r != [0, 0])
    }
    /// The terminal poll events of the control and byte lanes.
    #[cfg(target_os = "linux")]
    fn hangups(&self, timeout: i32) -> io::Result<[i16; 2]> {
        let mut fds = [&self.ctrl, &self.bytes].map(|s| libc::pollfd {
            fd: s.as_raw_fd(),
            events: libc::POLLRDHUP,
            revents: 0,
        });
        loop {
            // SAFETY: both sockets and the poll array stay live across poll.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
            if n >= 0 {
                return Ok(fds.map(|p| p.revents));
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
    /// macOS has no `POLLRDHUP`: a kqueue read filter whose low-water mark
    /// no payload reaches (capped at the buffer size, so a full lane may
    /// fire once; `EV_CLEAR`) reports the end of each lane (`EV_EOF`, as
    /// `POLLHUP`) or its error (`POLLERR`). Payload alone is `[0, 0]`.
    #[cfg(target_os = "macos")]
    fn hangups(&self, timeout: i32) -> io::Result<[i16; 2]> {
        use std::os::fd::{FromRawFd, OwnedFd};
        // SAFETY: kqueue takes no arguments; the descriptor is ours.
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new descriptor that nothing else owns.
        let kq = unsafe { OwnedFd::from_raw_fd(kq) };
        let watch = |i: usize, fd: i32| libc::kevent {
            ident: fd as libc::uintptr_t,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_LOWAT,
            data: libc::intptr_t::MAX,
            udata: i as *mut libc::c_void,
        };
        let changes = [
            watch(0, self.ctrl.as_raw_fd()),
            watch(1, self.bytes.as_raw_fd()),
        ];
        let deadline = (timeout >= 0)
            .then(|| std::time::Instant::now() + std::time::Duration::from_millis(timeout as u64));
        let mut registered = false;
        loop {
            let left = deadline.map(|d| {
                let left = d.saturating_duration_since(std::time::Instant::now());
                libc::timespec {
                    tv_sec: left.as_secs() as libc::time_t,
                    tv_nsec: left.subsec_nanos() as libc::c_long,
                }
            });
            // SAFETY: an all-zero kevent array is a valid output buffer.
            let mut events: [libc::kevent; 2] = unsafe { std::mem::zeroed() };
            let (list, count) = if registered {
                (std::ptr::null(), 0)
            } else {
                (changes.as_ptr(), 2)
            };
            // SAFETY: a live kqueue, live change and event arrays of their
            // lengths, and a timeout that outlives the call.
            let n = unsafe {
                libc::kevent(
                    kq.as_raw_fd(),
                    list,
                    count,
                    events.as_mut_ptr(),
                    2,
                    left.as_ref().map_or(std::ptr::null(), |t| t),
                )
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            registered = true;
            let mut out = [0i16; 2];
            for ev in &events[..n as usize] {
                let i = ev.udata as usize;
                // EV_ERROR: the watch failed; fflags: the socket's error.
                if ev.flags & libc::EV_ERROR != 0 || ev.fflags & !libc::NOTE_LOWAT != 0 {
                    out[i] |= libc::POLLERR;
                } else if ev.flags & libc::EV_EOF != 0 {
                    out[i] |= libc::POLLHUP;
                }
            }
            if out != [0, 0] || deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                return Ok(out);
            }
        }
    }
    /// One stderr line when the peer is lost (not after a revoke, nor after
    /// the peer's own proof of an orderly end). A detached thread writes it,
    /// so a stalled stderr reader cannot hold up `stop(true)` or the join in
    /// `Owner::drain`; the line may be lost. Not `eprintln!`: it panics on a
    /// closed pipe.
    fn lost(&self, why: std::fmt::Arguments) {
        if !self.closed.load(Ordering::SeqCst) && !self.ended.get().is_some_and(|ended| ended()) {
            let line = format!("iii exact files: peer lost: {why}\n");
            let _ = thread::Builder::new()
                .name("sealed-exact-file-log".into())
                .spawn(move || {
                    let _ = io::stderr().write_all(line.as_bytes());
                });
        }
    }
    /// A request that breaks the protocol (another generation, a sequence
    /// out of order) is a loss even when the peer's end proof is already
    /// there: the proof covers only the end of the lanes. Not after a revoke.
    fn violated(&self) {
        let _gate = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        if !self.closed.load(Ordering::SeqCst) {
            self.failure.send_replace(true);
        }
    }
    fn stop(&self, unexpected: bool) -> io::Result<()> {
        {
            let _gate = self.admission.lock().unwrap_or_else(|p| p.into_inner());
            // macOS: a revoke that finds the lanes already ended without
            // the END (the boot owner crashed) must not hide that loss
            // before the hangup watch reports it.
            #[cfg(target_os = "macos")]
            let unexpected = unexpected || self.disconnected(0).unwrap_or(true);
            if !self.closed.swap(true, Ordering::SeqCst)
                && unexpected
                && !self.ended.get().is_some_and(|ended| ended())
            {
                self.failure.send_replace(true);
            }
        }
        let stop = |s: &UnixStream| {
            let both = s.shutdown(Shutdown::Both);
            // macOS: after the peer's SHUT_WR (our read side is shut),
            // SHUT_RDWR fails (ENOTCONN) and shuts nothing: the peer would
            // see no EOF. SHUT_WR alone still works.
            #[cfg(target_os = "macos")]
            let _ = s.shutdown(Shutdown::Write);
            match both {
                Err(e) if e.kind() == io::ErrorKind::NotConnected => Ok(()),
                result => result,
            }
        };
        stop(&self.ctrl).and(stop(&self.bytes))
    }
}

fn spawn_service(
    channels: Arc<Channels>,
    run: impl FnOnce(&Channels) + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("sealed-exact-file".into())
        .spawn(move || {
            struct Stop(Arc<Channels>);
            impl Drop for Stop {
                fn drop(&mut self) {
                    let _ = self.0.stop(true);
                }
            }
            let guard = Stop(channels);
            run(&guard.0);
        })
}

pub(crate) struct Owner {
    channels: Arc<Channels>,
    worker: Mutex<Vec<JoinHandle<()>>>,
    panicked: AtomicBool,
    /// Until the service has ended: no write of the guest comes after.
    locks: Mutex<Vec<super::sqlite::HostLock>>,
}
impl Owner {
    #[cfg(test)]
    pub(crate) fn new(g: [u8; 32], files: Slots) -> io::Result<(Self, (UnixStream, UnixStream))> {
        Self::with_journals(g, files, HashSet::new())
    }
    /// `journals`: the slots that are the rollback journal of an SQLite
    /// database (`sqlite::admit`); their writes are checked.
    pub(crate) fn with_journals(
        g: [u8; 32],
        files: Slots,
        journals: HashSet<usize>,
    ) -> io::Result<(Self, (UnixStream, UnixStream))> {
        for (file, mode) in &files {
            if !file.metadata()?.is_file() {
                return Err(ERR(libc::EINVAL));
            }
            // SAFETY: F_GETFL only inspects a live descriptor.
            let f = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
            if f < 0 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            if f & libc::O_PATH != 0 {
                return Err(ERR(libc::EBADF));
            }
            let access = f & libc::O_ACCMODE;
            if !matches!(access, libc::O_RDONLY | libc::O_RDWR)
                || (*mode == GrantMode::ReadWrite
                    && (access != libc::O_RDWR || f & libc::O_APPEND != 0))
            {
                return Err(ERR(libc::EBADF));
            }
        }
        // P40: made under the descriptor lock on macOS, so no spawn of the
        // daemon inherits a lane end. Linux: `SOCK_CLOEXEC` (atomic).
        #[cfg(target_os = "macos")]
        let ((ctrl, peer), (bytes, data)) = (
            crate::sealed::platform::stream_pair()?,
            crate::sealed::platform::stream_pair()?,
        );
        #[cfg(not(target_os = "macos"))]
        let ((ctrl, peer), (bytes, data)) = (UnixStream::pair()?, UnixStream::pair()?);
        bytes.set_nonblocking(true)?;
        let channels = Arc::new(Channels {
            ctrl: ctrl.try_clone()?,
            bytes: bytes.try_clone()?,
            closed: AtomicBool::new(false),
            admission: Mutex::new(()),
            failure: tokio::sync::watch::channel(false).0,
            ended: Default::default(),
            #[cfg(target_os = "macos")]
            proved: Default::default(),
        });
        let session = channels.clone();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()?;
        let worker = spawn_service(session, move |channels| {
            if let Err(e) = rt.block_on(serve(g, files, journals, ctrl, bytes, channels)) {
                channels.lost(format_args!("service: {e}"));
            }
        })?;
        let mut owner = Self {
            channels,
            worker: Mutex::new(vec![worker]),
            panicked: AtomicBool::new(false),
            locks: Mutex::default(),
        };
        // If spawn fails, Owner::drop shuts down and joins the service.
        let monitor = spawn_service(owner.channels.clone(), |channels| {
            match channels.hangups(-1) {
                Ok([c, b]) => channels.lost(format_args!("lanes: ctrl={c:#x} bytes={b:#x}")),
                Err(e) => channels.lost(format_args!("lanes: {e}")),
            }
        })?;
        owner.worker.get_mut().unwrap().push(monitor);
        Ok((owner, (peer, data)))
    }
    /// Keeps the host locks of its files until `drain` has joined its service.
    pub(crate) fn hold(&self, locks: Vec<super::sqlite::HostLock>) {
        *self.locks.lock().unwrap_or_else(|p| p.into_inner()) = locks;
    }
    /// Per-generation operational loss, not a cleanup or operation receipt.
    pub(crate) fn failure_signal(&self) -> tokio::sync::watch::Receiver<bool> {
        self.channels.failure.subscribe()
    }
    pub(crate) fn revoke(&self) -> io::Result<()> {
        self.channels.stop(false)
    }
    /// A peer that ends in order: once `ended` holds, the lanes' end is no
    /// operational loss. The peer must keep the lanes open until it holds,
    /// so an earlier end (any crash) still is one. Set before the peer gets
    /// the lanes.
    pub(crate) fn end_when(
        &self,
        ended: impl Fn() -> bool + Send + Sync + 'static,
    ) -> io::Result<()> {
        self.channels
            .ended
            .set(Box::new(ended))
            .map_err(|_| ERR(libc::EBUSY))
    }
    /// macOS: the lanes end in order only after the boot owner's END frame
    /// (`end.rs`); any other end is a loss. Set before the peer gets the
    /// lanes.
    #[cfg(target_os = "macos")]
    pub(crate) fn end_on_frame(&self) -> io::Result<()> {
        let proved = self.channels.proved.clone();
        self.end_when(move || proved.load(Ordering::SeqCst))
    }
    /// Both service threads ended without a revoke or drain from here.
    #[cfg(test)]
    pub(crate) fn ended_by_itself(&self) -> bool {
        self.worker
            .lock()
            .is_ok_and(|w| w.iter().all(JoinHandle::is_finished))
    }
    pub(crate) fn drain(&self) -> io::Result<()> {
        // Once joined, cleanup does not depend on the peer's transport status.
        let _ = self.revoke();
        let mut guard = self.worker.lock().map_err(|_| ERR(libc::EIO))?;
        for worker in guard.drain(..) {
            if worker.join().is_err() {
                self.panicked.store(true, Ordering::Relaxed);
            }
        }
        self.hold(Vec::new());
        if self.panicked.load(Ordering::Relaxed) {
            Err(ERR(libc::EIO))
        } else {
            Ok(())
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}

/// The owner's first frame on the control lane, before any request:
/// `EFH1`, the generation, the slot count (u64 LE), then one access byte
/// per slot (0 read-only, 2 read-write: the `flags` of op 1). A client
/// takes every slot's mode from it, so no mode list travels in argv.
pub(super) const HELLO: &[u8; 4] = b"EFH1";
pub(super) fn access_of(mode: GrantMode) -> u8 {
    if mode == GrantMode::ReadOnly { 0 } else { 2 }
}
fn hello(g: &[u8; 32], files: &Slots) -> Vec<u8> {
    let mut frame = Vec::with_capacity(44 + files.len());
    frame.extend(HELLO);
    frame.extend(g);
    frame.extend((files.len() as u64).to_le_bytes());
    frame.extend(files.iter().map(|(_, mode)| access_of(*mode)));
    frame
}

fn reply(ctrl: &mut UnixStream, g: &[u8; 32], seq: u64, result: io::Result<u64>) -> io::Result<()> {
    let (status, value) = match result {
        Ok(n) => (0, n),
        Err(e) => (e.raw_os_error().unwrap_or(libc::EIO) as u64, 0),
    };
    let mut frame = [0; 56];
    frame[..32].copy_from_slice(g);
    for (dst, n) in frame[32..].chunks_exact_mut(8).zip([seq, status, value]) {
        dst.copy_from_slice(&n.to_le_bytes());
    }
    ctrl.write_all(&frame)
}

/// Linux puts FUSE_WRITE_KILL_SUIDGID on a guest write by a caller without
/// CAP_FSETID. The kernel's own clear on the mediator's write (it has no
/// CAP_FSETID) is the full rule. This explicit fchmod only clears set-user-ID,
/// and set-group-ID with group execute, on a file this service owns: fchmod
/// needs ownership and must not refuse a write that the kernel allows.
fn kill_set_id(file: &File) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta = file.metadata()?;
    // SAFETY: credential getter without arguments.
    let kill = set_id_to_clear(meta.mode(), meta.uid(), unsafe { libc::geteuid() });
    if kill != 0 {
        file.set_permissions(std::fs::Permissions::from_mode(
            meta.mode() & 0o7777 & !kill,
        ))?;
    }
    Ok(())
}

fn set_id_to_clear(mode: u32, owner: u32, euid: u32) -> u32 {
    const SUID: u32 = 0o4000;
    const SGID: u32 = 0o2000;
    const GROUP_EXEC: u32 = 0o010;
    if owner != euid {
        return 0;
    }
    let mut kill = mode & SUID;
    if mode & (SGID | GROUP_EXEC) == SGID | GROUP_EXEC {
        kill |= SGID;
    }
    kill
}

// The SDK decides buffer sizes. These positional reads run on the mediator's
// dedicated thread, never an engine executor. Do not accumulate an entire
// application request or mutate the shared file-description offset.
struct Positioned {
    file: File,
    offset: u64,
}
impl tokio::io::AsyncRead for Positioned {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        out: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        let n = self.file.read_at(out.initialize_unfilled(), self.offset)?;
        self.offset += n as u64;
        out.advance(n);
        std::task::Poll::Ready(Ok(()))
    }
}

async fn serve(
    g: [u8; 32],
    files: Slots,
    journals: HashSet<usize>,
    mut ctrl: UnixStream,
    bytes: UnixStream,
    channels: &Channels,
) -> io::Result<()> {
    let tx = tokio::net::UnixStream::from_std(bytes.try_clone()?)?;
    let output = OutputStream::to_writer(tx);
    let mut handles = HashMap::new();
    let mut next = 1u64;
    // Blocking here never holds up a revoke: it shuts the lane down.
    ctrl.write_all(&hello(&g, &files))?;
    for expected in 1..=u64::MAX {
        let mut frame = [0; 88];
        ctrl.read_exact(&mut frame)?;
        // macOS: the boot owner's END (only between frames). The proof,
        // then the ACK, then nothing more may come.
        #[cfg(target_os = "macos")]
        if frame == super::end::end_frame(&g) {
            // As any frame: not on a lane that already ended, nor after a
            // revoke.
            if channels.disconnected(0)? || channels.closed.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "END after a hangup",
                ));
            }
            channels.proved.store(true, Ordering::SeqCst);
            ctrl.write_all(&super::end::ack_frame(&g))?;
            return match ctrl.read(&mut [0]) {
                Ok(0) => Ok(()),
                Ok(_) => {
                    channels.violated();
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a frame after END",
                    ))
                }
                Err(e) => Err(e),
            };
        }
        let [seq, op, slot, handle, offset, size, flags]: [u64; 7] = std::array::from_fn(|i| {
            u64::from_le_bytes(frame[32 + i * 8..40 + i * 8].try_into().unwrap())
        });
        let broken = if frame[..32] != g {
            Some("generation")
        } else if seq != expected {
            Some("sequence")
        } else if channels.disconnected(0)? {
            Some("hangup")
        } else if channels.closed.load(Ordering::SeqCst) {
            Some("closed")
        } else {
            None
        };
        if let Some(broken) = broken {
            if matches!(broken, "generation" | "sequence") {
                channels.violated();
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{broken} (op {op}, seq {seq} of {expected})"),
            ));
        }
        let Some((file, mode)) = usize::try_from(slot).ok().and_then(|i| files.get(i)) else {
            reply(&mut ctrl, &g, seq, Err(ERR(libc::ENOENT)))?;
            continue;
        };
        let journal = usize::try_from(slot).is_ok_and(|i| journals.contains(&i));
        let access = handles
            .get(&handle)
            .filter(|&&(s, _)| s == slot)
            .map(|&(_, a)| a);
        let result = match op {
            1 if (handle, offset, size) == (0, 0, 0) => {
                if flags != u64::from(access_of(*mode)) {
                    Err(ERR(libc::EACCES))
                } else {
                    file.metadata().map(|m| m.len())
                }
            }
            2 if (handle, offset, size) == (0, 0, 0) => {
                let known = 3 | u64::from(EXACT_FILE_OPEN_FLAGS);
                let a = flags & 3;
                if *mode == GrantMode::ReadOnly && (a != 0 || flags & 0x200 != 0) {
                    Err(ERR(libc::EROFS))
                } else if flags & !known != 0 || a == 3 {
                    Err(ERR(libc::EOPNOTSUPP))
                } else if handles.len() >= 4096 {
                    Err(ERR(libc::EMFILE))
                } else if next == u64::MAX {
                    Err(ERR(libc::EOVERFLOW))
                } else {
                    let h = next;
                    next += 1;
                    handles.insert(h, (slot, a));
                    Ok(h)
                }
            }
            3..=5 if access.is_none() => Err(ERR(libc::EBADF)),
            3 | 4 if flags != 0 => Err(ERR(libc::EINVAL)),
            3 | 4
                if offset
                    .checked_add(size)
                    .is_none_or(|end| end > i64::MAX as u64) =>
            {
                Err(ERR(libc::EOVERFLOW))
            }
            3 if access == Some(1) => Err(ERR(libc::EBADF)),
            3 => {
                let source = Positioned {
                    file: file.try_clone()?,
                    offset,
                };
                reply(&mut ctrl, &g, seq, Ok(0))?;
                let mut input = InputStream::from_reader(source.take(size));
                let mut sent = 0;
                let mut failed = false;
                while let Some(item) = input.next().await {
                    if channels.closed.load(Ordering::SeqCst) {
                        return Err(ERR(libc::ECANCELED));
                    }
                    let Ok(piece) = item else {
                        failed = true;
                        break;
                    };
                    output.write(&piece).await.map_err(io::Error::other)?;
                    sent += piece.len() as u64;
                }
                if failed && sent == 0 {
                    Err(ERR(libc::EIO))
                } else {
                    Ok(sent)
                }
            }
            4 if *mode == GrantMode::ReadOnly => Err(ERR(libc::EROFS)),
            4 if access == Some(0) => Err(ERR(libc::EBADF)),
            4 if journal && size > MAX_JOURNAL_WRITE => Err(ERR(libc::EFBIG)),
            4 => {
                reply(&mut ctrl, &g, seq, Ok(0))?;
                // Limit the SDK reader itself: it cannot consume a subsequent payload.
                let rx = tokio::net::UnixStream::from_std(bytes.try_clone()?)?;
                let mut input = InputStream::from_reader(rx.take(size));
                let mut received = 0u64;
                let mut written = 0u64;
                let mut stopped = false;
                let mut killed = false;
                let mut error = None;
                let mut whole = Vec::new();
                while received < size {
                    let mut piece = input
                        .next()
                        .await
                        .ok_or_else(|| ERR(libc::EPIPE))?
                        .map_err(io::Error::other)?;
                    if piece.is_empty() || channels.closed.load(Ordering::SeqCst) {
                        return Err(ERR(libc::ECANCELED));
                    }
                    received += piece.len() as u64;
                    if journal {
                        // Check it whole, before its first byte is there.
                        whole.extend_from_slice(&piece);
                        if received < size {
                            continue;
                        }
                        piece = std::mem::take(&mut whole).into();
                    }
                    // Before the admission gate: only this thread changes the
                    // file, and a revoke must not wait for the check.
                    let checked = match journal.then(|| makes_super_journal(file, offset, &piece)) {
                        None | Some(Ok(false)) => Ok(()),
                        Some(Ok(true)) => Err(ERR(libc::EIO)),
                        Some(Err(e)) => Err(e),
                    };
                    if !stopped {
                        // Never hold admission while waiting for peer bytes.
                        let _gate = channels.admission.lock().unwrap_or_else(|p| p.into_inner());
                        if channels.closed.load(Ordering::SeqCst) {
                            return Err(ERR(libc::ECANCELED));
                        }
                        let ready = if killed {
                            Ok(())
                        } else {
                            killed = true;
                            kill_set_id(file)
                        };
                        let wrote = ready.and(checked).and_then(|()| {
                            let n = file.write_at(&piece, offset + written)?;
                            if journal && n < piece.len() {
                                settle_cut_write(file, offset, piece.len())?;
                            }
                            Ok(n)
                        });
                        match wrote {
                            Ok(n) => {
                                written += n as u64;
                                stopped = n < piece.len();
                            }
                            Err(e) => {
                                stopped = true;
                                if written == 0 {
                                    error = Some(e);
                                }
                            }
                        }
                    }
                }
                error.map_or(Ok(written), Err)
            }
            5 if (offset, size, flags) == (0, 0, 0) => {
                handles.remove(&handle);
                Ok(0)
            }
            // Truncate to `offset`, by handle or (0) by name. The size limit
            // is that of a write. No admission gate, as a sync: a big file
            // takes seconds, and `drain` waits for it.
            6 if *mode == GrantMode::ReadOnly => Err(ERR(libc::EROFS)),
            6 if handle != 0 && !matches!(access, Some(1 | 2)) => Err(ERR(libc::EBADF)),
            6 if (size, flags) != (0, 0) => Err(ERR(libc::EINVAL)),
            6 if offset > i64::MAX as u64 => Err(ERR(libc::EOVERFLOW)),
            6 => (|| {
                if journal && ends_with_super_journal(file, offset)? {
                    return Err(ERR(libc::EIO));
                }
                kill_set_id(file)?;
                file.set_len(offset)?;
                Ok(0)
            })(),
            // Sync the host file: all, or (`flags` 1) its data. No admission
            // gate: a revoke must not wait for the disk.
            7 if access.is_none() => Err(ERR(libc::EBADF)),
            7 if (offset, size) == (0, 0) && flags <= 1 => {
                let synced = if flags == 0 {
                    file.sync_all()
                } else {
                    file.sync_data()
                };
                synced.map(|()| 0)
            }
            1..=5 | 7 => Err(ERR(libc::EINVAL)),
            _ => Err(ERR(libc::EOPNOTSUPP)),
        };
        reply(&mut ctrl, &g, seq, result)?;
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn service_unwind_reports_loss_and_caches_join_error() -> io::Result<()> {
    let (ctrl, _peer) = UnixStream::pair()?;
    let (bytes, _data) = UnixStream::pair()?;
    let (tx, mut loss) = tokio::sync::watch::channel(false);
    let channels = Arc::new(Channels {
        ctrl,
        bytes,
        closed: AtomicBool::new(false),
        admission: Mutex::new(()),
        failure: tx,
        ended: Default::default(),
        #[cfg(target_os = "macos")]
        proved: Default::default(),
    });
    let worker = spawn_service(channels.clone(), |_| panic!("synthetic service unwind"))?;
    let owner = Owner {
        channels,
        worker: Mutex::new(vec![worker]),
        panicked: AtomicBool::new(false),
        locks: Mutex::default(),
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), loss.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(*loss.borrow());
    for _ in 0..2 {
        assert_eq!(owner.drain().unwrap_err().raw_os_error(), Some(libc::EIO));
    }
    assert!(owner.worker.lock().unwrap().is_empty());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::set_id_to_clear;

    #[test]
    fn the_explicit_set_id_clear_is_only_for_the_owner() {
        for (mode, kill) in [
            (0o106770, 0o6000),
            (0o104755, 0o4000),
            (0o102660, 0),
            (0o100644, 0),
        ] {
            assert_eq!(set_id_to_clear(mode, 1000, 1000), kill, "{mode:o}");
            // Another owner's file: fchmod would fail with EPERM. The
            // kernel clears the bits on the write itself.
            assert_eq!(set_id_to_clear(mode, 0, 1000), 0, "{mode:o}");
        }
    }

    /// P40 (macOS): the lanes are made under the descriptor lock, so a
    /// spawn of the daemon that holds it cannot inherit a lane end. While
    /// another thread holds the lock, `Owner::new` waits.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_lanes_are_made_under_the_descriptor_lock() {
        use std::time::Duration;
        let lock = crate::sealed::platform::fd_lock();
        let (tx, rx) = std::sync::mpsc::channel();
        let maker = std::thread::spawn(move || {
            let made = super::Owner::new([0; 32], vec![]).map(drop);
            tx.send(()).unwrap();
            made
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "lanes made while a spawn holds the descriptor lock"
        );
        drop(lock);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        maker.join().unwrap().unwrap();
    }
}
